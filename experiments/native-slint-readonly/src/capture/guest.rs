//! Slint view of committed, projected history rows. Driven by the isolated guest only.
use super::{ingest, signal_page, verify_saved, ClipboardItemQuery, Profile, Result};
use crate::guest_clipboard::{Listener, Sample};
use crate::{reader, view, RowView};
use serde_json::json;
use slint::{
    winit_030::{winit::event::WindowEvent, EventResult, WinitWindowAccessor},
    ComponentHandle, Model, ModelRc, Timer, VecModel,
};
use sqlx::SqlitePool;
use std::{
    cell::Cell,
    io::Write,
    rc::Rc,
    time::{Duration, Instant},
};

mod interaction;
pub(crate) use interaction::{existing, interact, resident::run as resident};

slint::slint! {
    #[edition = "1.19"]
    import { VerticalBox, HorizontalBox } from "std-widgets.slint";
    export struct Entry { summary: string, detail: string, key: string }
    export component CapturePanel inherits Window {
        title: "Paste3000  /  Synthetic capture";
        width: 430px;
        height: 342px;
        background: #111619;
        in property <[Entry]> rows;
        in property <string> activity;
        in property <string> session;
        in property <string> status;
        in property <string> current;
        callback choose(string);
        callback wake();
        out property <length> first-row-y: list.absolute-position.y + 30px;
        VerticalBox {
            padding: 18px;
            spacing: 10px;
            HorizontalBox {
                Text { text: "Paste3000"; font-size: 23px; font-weight: 700; color: #f2f1e9; }
                Text { text: root.session; horizontal-alignment: right; vertical-alignment: center; font-size: 13px; color: #f1cd52; }
            }
            Text { text: "Synthetic text only   /   Isolated Windows guest"; font-size: 13px; color: #b5c5ca; }
            Rectangle { height: 1px; background: #445256; }
            Text { text: root.status; color: #f2f1e9; font-size: 15px; font-weight: 600; }
            list := Rectangle {
                vertical-stretch: 1;
                for row[i] in root.rows : Rectangle {
                    y: i * 65px;
                    height: 60px;
                    background: #1b2226;
                    border-radius: 2px;
                    Rectangle { x: 0; width: 3px; height: parent.height; background: root.current == row.key ? #f1cd52 : #425357; }
                    Text { x: 14px; y: 8px; width: parent.width - 24px; text: row.summary; color: #f2f1e9; font-size: 16px; overflow: elide; }
                    Text { x: 14px; y: 32px; width: parent.width - 24px; text: row.detail; color: #b5c5ca; font-size: 12px; overflow: elide; }
                    TouchArea { clicked => { root.choose(row.key); } }
                }
            }
            Text { text: root.activity; color: #f1cd52; font-size: 14px; }
            Text { text: "Shared SQLite history   /   Native Slint preview"; color: #b5c5ca; font-size: 12px; }
        }
    }
}

fn display(panel: &CapturePanel, page: reader::Page) {
    let rows = page
        .rows
        .into_iter()
        .take(2)
        .map(|row| {
            let RowView {
                key,
                summary,
                detail,
            } = view(row);
            Entry {
                key,
                summary,
                detail,
            }
        })
        .collect::<Vec<_>>();
    panel.set_rows(ModelRc::new(VecModel::from(rows)));
}

fn measure_fts(pool: &SqlitePool, rt: &crate::Runtime) -> Result<Vec<f64>> {
    let query = ClipboardItemQuery {
        keyword: Some("needle".into()),
        ..Default::default()
    };
    (0..10)
        .map(|_| {
            let t = Instant::now();
            let page = rt.block_on(reader::page(pool, &query))?;
            let ms = millis(t);
            if page.total != 1429
                || page.rows.len() != reader::fixture::PAGE_SIZE as usize
                || !page.has_more
            {
                return Err("10k FTS result mismatch".into());
            }
            Ok(ms)
        })
        .collect()
}

pub(crate) fn paired(started: Instant) -> Result<()> {
    let soak = crate::bench::guard()?;
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("software".into())
        .select()?;
    for index in 0..3 {
        let start = if index == 0 { started } else { Instant::now() };
        let round = crate::bench::Round::open(index, start)?;
        let panel = CapturePanel::new()?;
        let entries = round
            .rows
            .iter()
            .map(|s| Entry {
                summary: s.as_str().into(),
                detail: "Synthetic history".into(),
                key: "".into(),
            })
            .collect::<Vec<_>>();
        panel.set_rows(ModelRc::new(VecModel::from(entries)));
        panel.set_session(format!("Session {} / 3", index + 1).into());
        panel.set_status("10,000 fixture items".into());
        panel.set_activity("Listening for notifications".into());
        first_draw(&panel)?;
        round.drawn()?;
        if index == 2 {
            Timer::single_shot(
                if soak {
                    Duration::from_secs(330)
                } else {
                    Duration::from_millis(500)
                },
                || {
                    let _ = slint::quit_event_loop();
                },
            );
            slint::run_event_loop_until_quit()?;
        }
        panel.hide()?;
    }
    println!("PAIR_PASS");
    Ok(())
}

fn millis(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.0
}

#[derive(Default)]
struct Counts {
    events: usize,
    refreshes: usize,
    inserted: usize,
    dedup: usize,
    filtered: usize,
}

fn exercise(
    panel: &CapturePanel,
    pool: &SqlitePool,
    listener: &Listener,
    rt: &crate::Runtime,
) -> Result<Counts> {
    let mut counts = Counts::default();
    for (sample, id, committed_id) in [
        (Sample::Alpha, "m2-a", "m2-a"),
        (Sample::Beta, "m2-b", "m2-b"),
        (Sample::Alpha, "m2-c", "m2-a"),
        (Sample::Filtered, "m2-skip", ""),
    ] {
        let text = listener.capture(sample)?;
        let mut event = None;
        rt.block_on(ingest(pool, id, &text, |update| event = Some(update)))?;
        let Some(event) = event else {
            if !committed_id.is_empty() {
                return Err("missing commit notification".into());
            }
            counts.filtered += 1;
            continue;
        };
        if event.id != committed_id || event.deduplicated != (id != committed_id) {
            return Err("unexpected capture identity".into());
        }
        counts.events += 1;
        if event.deduplicated {
            counts.dedup += 1;
        } else {
            counts.inserted += 1;
        }
        let page = rt.block_on(signal_page(pool))?;
        if page.total != counts.inserted as i64 {
            return Err("list count mismatch".into());
        }
        display(panel, page);
        let rows = panel.get_rows();
        if rows.row_count() != counts.inserted
            || !(0..rows.row_count()).any(|i| {
                rows.row_data(i)
                    .is_some_and(|row| row.key.as_str() == event.id && row.summary.as_str() == text)
            })
        {
            return Err("commit missing from projected Slint model".into());
        }
        panel.set_current(event.id.into());
        counts.refreshes += 1;
        panel.set_status(format!("Captured text   /   {} unique", counts.inserted).into());
        panel.set_activity(
            format!(
                "{} updates    ·    {} duplicate    ·    {} list refreshes",
                counts.events, counts.dedup, counts.refreshes
            )
            .into(),
        );
    }
    rt.block_on(verify_saved(pool, "m2-a", "m2-b"))?;
    Ok(counts)
}

// The winit hook runs *before* Slint draws. Queue the exit through winit so
// control returns to the caller only once this redraw has been dispatched.
fn first_draw(panel: &CapturePanel) -> Result<()> {
    let seen = Rc::new(Cell::new(false));
    let first = seen.clone();
    panel.window().on_winit_window_event(move |_, event| {
        if matches!(event, WindowEvent::RedrawRequested) && !first.replace(true) {
            slint::quit_event_loop().expect("queue redraw completion");
        }
        EventResult::Propagate
    });
    panel.show()?;
    let timeout = Timer::default();
    timeout.start(
        slint::TimerMode::SingleShot,
        Duration::from_secs(15),
        || {
            slint::quit_event_loop().expect("frame timeout");
        },
    );
    slint::run_event_loop_until_quit()?;
    if !seen.get() {
        return Err("missing populated redraw".into());
    }
    Ok(())
}

pub(crate) fn run(started: Instant, soak: bool) -> Result<()> {
    reader::require_guest()?;
    let runner = std::path::PathBuf::from(std::env::var("RUNNER_TEMP")?).canonicalize()?;
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let seed = Instant::now();
    let mut profile = rt.block_on(Profile::create(&runner))?;
    let fixture_ms = millis(seed);
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("software".into())
        .select()?;
    for round in 0..3 {
        let start = if round == 0 { started } else { Instant::now() };
        let session = rt.block_on(profile.open())?;
        let pool = &session.pool;
        if round > 0 {
            rt.block_on(verify_saved(pool, "m2-a", "m2-b"))?;
            let reset = rt.block_on(
                sqlx::query("DELETE FROM clipboard_items WHERE id IN ('m2-a','m2-b')")
                    .execute(pool),
            )?;
            if reset.rows_affected() != 2 {
                return Err("unexpected synthetic reset count".into());
            }
        }
        let listener = Listener::start()?;
        let ready_ms = millis(start);
        let panel = CapturePanel::new()?;
        let page = rt.block_on(reader::page(pool, &ClipboardItemQuery::default()))?;
        if page.total != 10_000 || page.rows.len() != reader::fixture::PAGE_SIZE as usize {
            return Err("missing initial history".into());
        }
        display(&panel, page);
        panel.set_session(format!("Session {} / 3", round + 1).into());
        panel.set_status("10,000 fixture items".into());
        panel.set_activity("Listening for synthetic text".into());
        first_draw(&panel)?;
        let first_frame_ms = millis(start);
        let fts = measure_fts(pool, &rt)?;
        let counts = exercise(&panel, pool, &listener, &rt)?;
        let sample = json!({"round":round,"readyMs":ready_ms,"firstFrameMs":first_frame_ms,
            "fixtureMs":if round == 0 { fixture_ms } else { 0.0 }, "ftsMs":fts,
            "events":counts.events,"refreshes":counts.refreshes,"inserted":counts.inserted,
            "dedup":counts.dedup,"filtered":counts.filtered});
        println!("M2_SAMPLE {sample}");
        if round == 2 {
            Timer::single_shot(Duration::from_millis(250), || {
                println!("M2_SCREENSHOT_READY");
                std::io::stdout().flush().expect("flush readiness");
            });
            Timer::single_shot(
                if soak {
                    Duration::from_secs(331)
                } else {
                    Duration::from_millis(2000)
                },
                || {
                    slint::quit_event_loop().expect("finish screenshot window");
                },
            );
            slint::run_event_loop_until_quit()?;
        }
        panel.hide()?;
        drop(panel);
        listener.stop()?;
        rt.block_on(session.close());
    }
    let check = rt.block_on(profile.open())?;
    rt.block_on(verify_saved(&check.pool, "m2-a", "m2-b"))?;
    rt.block_on(check.close());
    profile.0.close()?;
    println!("M2_PASS");
    Ok(())
}
