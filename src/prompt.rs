//! The "send the crash report?" sheet for agg-gui apps (feature `agg-gui`).
//!
//! Place it above the app in the root `Stack` when [`Reporter::next_step`] is
//! [`NextStep::Ask`](crate::NextStep::Ask); each button records the answer and closes the sheet.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use agg_gui::{
    Button, FlexColumn, FlexRow, Font, HAnchor, Insets, Label, ModalSheet, Size, Spacer, VAnchor,
    Widget,
};

use crate::{Answer, Reporter};

/// The sheet asking whether to send `count` saved reports. `app_name` is the app's display name.
pub fn sheet(
    reporter: &Reporter,
    app_name: &str,
    count: usize,
    font: Arc<Font>,
) -> Box<dyn Widget> {
    let visible = Rc::new(Cell::new(true));
    let button = |label: &str, answer: Answer, name: &str| {
        let (reporter, visible) = (reporter.clone(), Rc::clone(&visible));
        Button::new(label, Arc::clone(&font))
            .with_name(name)
            .on_click(move || {
                reporter.answer(answer);
                visible.set(false);
            })
    };
    let buttons = FlexRow::new()
        .with_gap(8.0)
        .with_h_anchor(HAnchor::STRETCH)
        .add(Box::new(
            button("Never ask", Answer::Never, "crash-report-never")
                .with_subtle()
                .with_active_fn(|| false),
        ))
        .add_flex(Box::new(FlexRow::new()), 1.0)
        .add(Box::new(
            button("Don't send", Answer::DontSend, "crash-report-dont-send")
                .with_subtle()
                .with_active_fn(|| false)
                .with_cancel_action(),
        ))
        .add(Box::new(button(
            "Always send",
            Answer::Always,
            "crash-report-always",
        )))
        .add(Box::new(
            button("Send", Answer::SendOnce, "crash-report-send").with_default_action(),
        ));

    let reports = if count == 1 {
        "a crash report".to_string()
    } else {
        format!("{count} crash reports")
    };
    let content = FlexColumn::new()
        .with_gap(10.0)
        .with_inner_padding(Insets::all(20.0))
        .with_h_anchor(HAnchor::STRETCH)
        .with_v_anchor(VAnchor::STRETCH)
        .add(Box::new(
            Label::new(
                format!("{app_name} closed unexpectedly. Send {reports}?"),
                Arc::clone(&font),
            )
            .with_font_size(16.0)
            .with_strong(true)
            .with_wrap(true),
        ))
        .add(Box::new(
            Label::new(
                "A report holds the error message, the app's version, your operating system \
                 and a list of code addresses. It holds none of your files, and your home \
                 folder's name is removed. It goes to MatterHackers' crash reporter and helps \
                 fix the bug.",
                Arc::clone(&font),
            )
            .with_font_size(13.0)
            .with_dim(true)
            .with_wrap(true),
        ))
        .add_flex(Box::new(Spacer::new()), 1.0)
        .add(Box::new(buttons));

    let dont_send = reporter.clone();
    let close = Rc::clone(&visible);
    Box::new(
        ModalSheet::new(visible, Box::new(content))
            .with_panel_size(Size::new(560.0, 230.0))
            .with_cancel_action(move || {
                dont_send.answer(Answer::DontSend);
                close.set(false);
            }),
    )
}
