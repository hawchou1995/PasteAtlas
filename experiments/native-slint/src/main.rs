//! Disposable feasibility spike; synthetic guest data only.
mod focus_lab;
use slint::{ComponentHandle, Model, ModelRc, SharedString, Timer, VecModel};
use std::{rc::Rc, time::{Duration, Instant}};

slint::slint! {
    import { ListView, LineEdit, VerticalBox } from "std-widgets.slint";
    export component Panel inherits Window {
        title: "Paste3000 Native Lab";
        width: 360px;
        height: 600px;
        background: #172024;
        in property <[string]> rows;
        in-out property <string> query;
        in-out property <string> selected;
        callback search(string);
        callback choose(string);
        VerticalBox {
            padding: 12px;
            spacing: 8px;
            Text { text: "Paste3000 / NATIVE LAB"; color: #e8c24b; font-size: 19px; }
            LineEdit {
                placeholder-text: "Search synthetic history";
                text <=> root.query;
                edited(value) => { root.search(value); }
            }
            Text { text: "Synthetic entries | " + root.rows.length; color: #b6c7ce; }
            ListView {
                for row in root.rows : Rectangle {
                    height: 56px;
                    background: root.selected == row ? #4e4429 : #222e34;
                    border-color: #495b64;
                    border-width: 1px;
                    Text {
                        x: 8px; y: 8px; width: parent.width - 16px;
                        text: row; color: #e3e8e9; overflow: elide;
                    }
                    TouchArea { clicked => { root.choose(row); } }
                }
            }
            Text { text: root.selected; color: #e8c24b; overflow: elide; }
            Text { text: "Prototype only | Made with Slint"; color: #9caeb7; font-size: 12px; }
        }
    }
}

const COUNT: usize = 10_000;
fn fixture() -> Vec<SharedString> {
    (0..COUNT).map(|i| format!("Fixture {i:05} / 剪贴板 / test row").into()).collect()
}
fn filtered(items: &[SharedString], query: &str) -> Vec<SharedString> {
    items.iter().filter(|item| item.as_str().contains(query)).cloned().collect()
}
fn foreground() -> usize {
    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() as usize }
}
fn event(start: Instant, name: &str, extra: &str) {
    println!(r#"{{"event":"{name}","elapsedMs":{}{extra}}}"#, start.elapsed().as_millis());
    use std::io::Write;
    std::io::stdout().flush().expect("event flush");
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mode = std::env::args().nth(1);
    if !matches!(mode.as_deref(), Some("--guest-benchmark" | "--guest-focus"))
        || std::env::var("GITHUB_ACTIONS").as_deref() != Ok("true")
        || std::env::var("RUNNER_ENVIRONMENT").as_deref() != Ok("github-hosted")
        || std::env::var("RUNNER_OS").as_deref() != Ok("Windows") {
        return Err("This lab only runs in the disposable Windows CI guest".into());
    }
    let start = Instant::now();
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("software".into())
        .with_winit_window_attributes_hook(|attrs| attrs.with_active(false))
        .select()?;
    let items = Rc::new(fixture());
    let panel = Panel::new()?;
    panel.set_rows(ModelRc::new(VecModel::from(items.as_ref().clone())));
    let weak = panel.as_weak();
    let data = Rc::clone(&items);
    panel.on_search(move |query| {
        if let Some(p) = weak.upgrade() {
            p.set_rows(ModelRc::new(VecModel::from(filtered(&data, query.as_str()))));
            p.set_selected("".into());
        }
    });
    let weak = panel.as_weak();
    panel.on_choose(move |row| {
        if let Some(p) = weak.upgrade() { p.set_selected(row); }
    });
    if mode.as_deref() == Some("--guest-focus") {
        let target = std::env::args().nth(2).ok_or("missing target")?.parse()?;
        let pid = std::env::args().nth(3).ok_or("missing pid")?.parse()?;
        return focus_lab::run(panel, start, target, pid);
    }
    Timer::single_shot(Duration::ZERO, move || event(start, "ready", ",\"rows\":10000"));
    let weak = panel.as_weak();
    Timer::single_shot(Duration::from_secs(20), move || {
        let p = weak.upgrade().expect("panel");
        let previous = foreground();
        let begin = Instant::now();
        p.show().expect("show native panel");
        let api_ms = begin.elapsed().as_millis();
        let weak = p.as_weak();
        Timer::single_shot(Duration::from_millis(1), move || {
            let p = weak.upgrade().expect("panel");
            event(start, "first_open", &format!(",\"showApiMs\":{api_ms},\"nextTickMs\":{},\"visible\":{},\"priorForegroundExists\":{},\"foregroundPreserved\":{}", begin.elapsed().as_millis(), p.window().is_visible(), previous != 0, previous != 0 && previous == foreground()));
            let search_start = Instant::now();
            p.invoke_search("Fixture 09999".into());
            let rows = p.get_rows();
            assert_eq!(rows.row_count(), 1);
            p.invoke_choose(rows.row_data(0).expect("one match"));
            assert!(p.get_selected().as_str().contains("09999"));
            event(start, "search_select", &format!(",\"elapsedSearchSelectMicros\":{},\"matches\":1", search_start.elapsed().as_micros()));
            p.invoke_search("".into());
            assert_eq!(p.get_rows().row_count(), COUNT);
        });
    });
    let weak = panel.as_weak();
    Timer::single_shot(Duration::from_secs(28), move || {
        weak.upgrade().expect("panel").hide().expect("hide");
        event(start, "hidden", "");
    });
    let weak = panel.as_weak();
    Timer::single_shot(Duration::from_secs(46), move || {
        let p = weak.upgrade().expect("panel");
        let previous = foreground();
        let begin = Instant::now();
        p.show().expect("reopen");
        let api_ms = begin.elapsed().as_millis();
        let weak = p.as_weak();
        Timer::single_shot(Duration::from_millis(1), move || {
            let p = weak.upgrade().expect("panel");
            event(start, "reopen", &format!(",\"showApiMs\":{api_ms},\"nextTickMs\":{},\"visible\":{},\"priorForegroundExists\":{},\"foregroundPreserved\":{}", begin.elapsed().as_millis(), p.window().is_visible(), previous != 0, previous != 0 && previous == foreground()));
        });
    });
    Timer::single_shot(Duration::from_secs(53), move || {
        event(start, "finished", "");
        slint::quit_event_loop().expect("quit");
    });
    slint::run_event_loop_until_quit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fixture_search_exact_and_empty() {
        let rows = fixture();
        assert_eq!(filtered(&rows, "").len(), COUNT);
        assert_eq!(filtered(&rows, "Fixture 09999").len(), 1);
        assert_eq!(filtered(&rows, "剪贴板").len(), COUNT);
        assert!(filtered(&rows, "not present").is_empty());
    }
}
