//! The modules loaded into the process and the frame each instruction pointer falls in.
//!
//! The server keeps one Breakpad symbol file per build, under the module's debug id, and looks
//! frames up by their offset from the module's load address. Both come from here: the load
//! address and size from the loader's own list (findshlibs), the id from the module's build id
//! (PE CodeView GUID and age, ELF GNU build id, Mach-O LC_UUID), spelled the way Breakpad's
//! `MODULE` line spells it.

use debugid::DebugId;
use findshlibs::{Segment, SharedLibrary, SharedLibraryId, TargetSharedLibrary};
use serde::Serialize;

/// One loaded module.
#[derive(Clone, Debug)]
pub struct Module {
    /// The file name only: a full path can hold the user's name.
    pub name: String,
    /// Breakpad's spelling of the module's debug id, when it has one.
    pub debug_id: Option<String>,
    pub start: u64,
    pub end: u64,
}

/// One stack frame as the server receives it (`native_frames` in the report).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct NativeFrame {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub module: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub debug_id: Option<String>,
    pub offset: u64,
}

/// The modules loaded now.
pub fn loaded_modules() -> Vec<Module> {
    let mut modules = Vec::new();
    TargetSharedLibrary::each(|library| {
        let first_segment = library.actual_load_addr().0 as u64;
        let start = breakpad_base(library);
        let len = library.len() as u64;
        let path = library.name().to_string_lossy().into_owned();
        let name = path
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(path.as_str())
            .to_string();
        modules.push(Module {
            name,
            debug_id: library.debug_id().and_then(breakpad_id),
            start,
            end: first_segment.saturating_add(len),
        });
    });
    modules
}

/// The address Breakpad's symbol addresses count from.
///
/// findshlibs' `actual_load_addr` is where the module's first segment landed, which is the base
/// on Linux (a PIE's first PT_LOAD is at 0) but not on Windows, where the first segment is
/// `.text` at RVA 0x1000 and Breakpad counts from the image base (RVAs); macOS counts from
/// `__TEXT`, which `__PAGEZERO` may precede.
fn breakpad_base<L: SharedLibrary>(library: &L) -> u64 {
    if cfg!(windows) {
        return library.virtual_memory_bias().0 as u64;
    }
    if cfg!(target_os = "macos") {
        if let Some(text) = library.segments().find(|s| s.name() == "__TEXT") {
            return text.actual_virtual_memory_address(library).0 as u64;
        }
    }
    library.actual_load_addr().0 as u64
}

/// The frame an instruction pointer makes: its module, that module's id, and its offset from
/// the module's load address. An address in no known module keeps the raw address as its
/// offset, with no module.
pub fn frame_for(ip: u64, modules: &[Module]) -> NativeFrame {
    match modules.iter().find(|m| m.start <= ip && ip < m.end) {
        Some(module) => NativeFrame {
            module: Some(module.name.clone()),
            debug_id: module.debug_id.clone(),
            offset: ip - module.start,
        },
        None => NativeFrame {
            module: None,
            debug_id: None,
            offset: ip,
        },
    }
}

/// A build id in Breakpad's spelling: upper-case hex, then the age (or 0).
fn breakpad_id(id: SharedLibraryId) -> Option<String> {
    let debug_id = match id {
        SharedLibraryId::Uuid(bytes) => DebugId::from_uuid(uuid::Uuid::from_bytes(bytes)),
        SharedLibraryId::GnuBuildId(bytes) => from_build_id(&bytes),
        SharedLibraryId::PdbSignature(guid, age) => DebugId::from_guid_age(&guid, age).ok()?,
        _ => return None,
    };
    // Breakpad prints the whole id upper-case; debugid prints the age in lower case.
    Some(debug_id.breakpad().to_string().to_uppercase())
}

/// An ELF build id as Breakpad reads it: its first 16 bytes as a GUID, whose first three
/// fields are stored little-endian (so they are byte-swapped on the way to a UUID).
fn from_build_id(build_id: &[u8]) -> DebugId {
    let mut bytes = [0u8; 16];
    let len = build_id.len().min(16);
    bytes[..len].copy_from_slice(&build_id[..len]);
    bytes[0..4].reverse();
    bytes[4..6].reverse();
    bytes[6..8].reverse();
    DebugId::from_uuid(uuid::Uuid::from_bytes(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elf_build_ids_are_spelled_as_breakpad_spells_them() {
        // Breakpad's own example: build id b4 ab 30 ... becomes 30ABB4...
        let build_id = [
            0xb4, 0xab, 0x30, 0x1c, 0x21, 0x47, 0x35, 0x77, 0x07, 0x23, 0x45, 0x6a, 0x23, 0x19,
            0x3e, 0x45, 0xff, 0xff,
        ];
        assert_eq!(
            from_build_id(&build_id).breakpad().to_string(),
            "1C30ABB4472177350723456A23193E450"
        );
    }

    #[test]
    fn pdb_signatures_keep_their_age() {
        let guid = [
            0xe0, 0x04, 0x25, 0x3f, 0x11, 0x89, 0xd3, 0x4f, 0x9a, 0x0c, 0x03, 0x05, 0xe8, 0x2c,
            0x33, 0x01,
        ];
        // The GUID's first three fields are little-endian in the PDB; Breakpad prints them as
        // numbers, then the last 8 bytes as they are, then the age in hex.
        assert_eq!(
            breakpad_id(SharedLibraryId::PdbSignature(guid, 0x1a)).unwrap(),
            "3F2504E089114FD39A0C0305E82C33011A"
        );
    }

    #[test]
    fn the_running_program_is_a_module_with_an_id() {
        let modules = loaded_modules();
        let here = frame_for(
            the_running_program_is_a_module_with_an_id as *const () as usize as u64,
            &modules,
        );
        assert!(here.module.is_some(), "{modules:?}");
        assert!(here.debug_id.is_some(), "{here:?}");
        assert!(here.offset > 0);
    }

    #[test]
    fn an_address_in_no_module_keeps_its_raw_value() {
        let frame = frame_for(7, &[]);
        assert_eq!(
            frame,
            NativeFrame {
                module: None,
                debug_id: None,
                offset: 7
            }
        );
    }
}
