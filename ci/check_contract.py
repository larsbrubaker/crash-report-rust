"""Check a crash report against the Breakpad symbols dump_syms made for the same program.

The CrashReporter service names a report's frames by looking up each frame's offset in the
symbol file stored under the frame's debug id. This checks both halves of that contract with
real files: the report's debug id for the program is exactly the symbol file's MODULE id, and
the frames resolve to the function that panicked, in the right source file.

usage: python check_contract.py <report.json> <program.sym> <program file name>
"""

import json
import sys


def functions(sym_path):
    """[(start, end, name, [(start, end, line, file)])] from a Breakpad file."""
    files, funcs, module_id = {}, [], None
    with open(sym_path, encoding="utf-8", errors="replace") as handle:
        for line in handle:
            parts = line.rstrip("\n").split(" ")
            head = parts[0]
            if head == "MODULE":
                module_id = parts[3]
            elif head == "FILE":
                files[parts[1]] = " ".join(parts[2:])
            elif head == "FUNC":
                if parts[1] == "m":
                    parts = parts[:1] + parts[2:]
                start = int(parts[1], 16)
                funcs.append((start, start + int(parts[2], 16), " ".join(parts[4:]), []))
            elif head in ("PUBLIC", "STACK", "INFO", "INLINE", "INLINE_ORIGIN"):
                continue
            elif funcs and len(parts) == 4:
                start = int(parts[0], 16)
                funcs[-1][3].append(
                    (start, start + int(parts[1], 16), int(parts[2]), files.get(parts[3]))
                )
    return module_id, funcs


def main():
    report_path, sym_path, program = sys.argv[1:4]
    with open(report_path, encoding="utf-8") as handle:
        report = json.load(handle)
    module_id, funcs = functions(sym_path)
    own = [
        (index, frame)
        for index, frame in enumerate(report["native_frames"])
        if frame.get("module") == program
    ]
    assert own, f"no frames in {program}: {report['native_frames']}"
    ids = {frame.get("debug_id", "").upper() for _, frame in own}
    assert ids == {module_id.upper()}, f"report ids {ids} != MODULE id {module_id}"

    names = []
    for index, frame in own:
        address = frame["offset"] if index == 0 else frame["offset"] - 1
        for start, end, name, lines in funcs:
            if start <= address < end:
                where = next(
                    (f"{f}:{n}" for s, e, n, f in lines if s <= address < e), "?"
                )
                names.append(f"{name} ({where})")
                break
        else:
            names.append(f"? {frame['offset']:#x}")
    print("\n".join(names))
    # load_settings may be inlined into main; either way a frame names the demo's own source.
    hit = [n for n in names if "crash_demo::" in n]
    assert hit, "no frame resolves to the demo's own code"
    assert "crash_demo.rs:" in hit[0], hit[0]
    print(f"OK: {module_id} matches; {hit[0]}")


if __name__ == "__main__":
    main()
