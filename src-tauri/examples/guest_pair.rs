//! A separate, feature-gated WebView2 benchmark. No application plugins or product paths.
#![cfg_attr(not(windows), allow(dead_code))]
#[cfg(windows)]
#[path = "../../experiments/host-benchmark/bench.rs"]
mod bench;

#[cfg(not(windows))]
fn main() {
    panic!("requires disposable Windows guest");
}

#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use std::{
        cell::RefCell,
        io::Write,
        sync::mpsc,
        thread,
        time::{Duration, Instant},
    };
    use tauri::{RunEvent, WebviewUrl, WebviewWindowBuilder};
    let started = Instant::now();
    let soak = bench::guard()?;
    thread_local! {static ACTIVE: RefCell<Option<bench::Round>> = const { RefCell::new(None) };}

    // The Win32 notification HWND stays on the UI thread. Build the WebView
    // from a worker so the UI thread can pump WebView2 initialization events.
    let app = tauri::Builder::default().build(tauri::generate_context!())?;
    let handle = app.handle().clone();
    let worker = thread::spawn(move || {
        let drive = || -> Result<(), Box<dyn std::error::Error>> {
            let data = tempfile::Builder::new()
                .prefix("pair-webview-")
                .tempdir_in(std::env::current_dir()?)?;
            for index in 0..3 {
                let start = if index == 0 { started } else { Instant::now() };
                let (ready, rows) = mpsc::sync_channel(1);
                handle.run_on_main_thread(move || {
                    let result = bench::Round::open(index, start)
                        .map(|round| {
                            let rows = round.rows.clone();
                            ACTIVE.with(|r| r.replace(Some(round)));
                            rows
                        })
                        .map_err(|_| "paired initialization failed");
                    let _ = ready.send(result);
                })?;
                let rows = rows.recv_timeout(Duration::from_secs(30))??;
                let initial = serde_json::json!({"rows":rows,"index":index});
                let (signal, drawn) = mpsc::sync_channel(1);
                let title = format!("PAIR_DRAWN_{index}");
                let win = WebviewWindowBuilder::new(
                    &handle,
                    format!("pair-{index}"),
                    WebviewUrl::App("index.html".into()),
                )
                .inner_size(430., 342.)
                .resizable(false)
                .data_directory(data.path().to_owned())
                .on_navigation(|url| {
                    url.host_str() == Some("tauri.localhost")
                        && matches!(url.scheme(), "http" | "https")
                })
                .initialization_script(format!("window.__PAIR={initial};"))
                .on_document_title_changed(move |_, value| {
                    if value == title {
                        let _ = signal.try_send(());
                    }
                })
                .build()?;
                drawn.recv_timeout(Duration::from_secs(30))?;
                let (record, done) = mpsc::sync_channel(1);
                handle.run_on_main_thread(move || {
                    let ok = ACTIVE.with(|r| {
                        r.borrow()
                            .as_ref()
                            .is_some_and(|round| round.drawn().is_ok())
                    });
                    let _ = record.send(ok);
                })?;
                if !done.recv_timeout(Duration::from_secs(30))? {
                    return Err("paired read failed".into());
                }
                if index == 2 {
                    thread::sleep(if soak {
                        Duration::from_secs(330)
                    } else {
                        Duration::from_millis(500)
                    });
                }
                win.destroy()?;
                let (tx, rx) = mpsc::sync_channel(1);
                handle.run_on_main_thread(move || {
                    ACTIVE.with(|r| drop(r.take()));
                    let _ = tx.send(());
                })?;
                rx.recv_timeout(Duration::from_secs(15))?;
            }
            println!("PAIR_PASS");
            std::io::stdout().flush()?;
            Ok(())
        };
        let ok = drive().is_ok();
        handle.exit(if ok { 0 } else { 1 });
        ok
    });
    let code = app.run_return(|_, event| {
        if let RunEvent::ExitRequested {
            api, code: None, ..
        } = event
        {
            api.prevent_exit();
        }
    });
    if code != 0 || worker.join().ok() != Some(true) {
        return Err("paired WebView2 guest failed".into());
    }
    Ok(())
}
