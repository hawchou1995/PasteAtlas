//! Isolated Slint guest. Read-only by default, synthetic capture by explicit mode.
#[cfg(windows)]
mod capture;
#[cfg(windows)]
mod guest_clipboard;
#[cfg(windows)]
mod guest_editor;
#[cfg(windows)]
mod guest_formats;
#[cfg(windows)]
mod guest_hotkey;
#[cfg(windows)]
#[path = "../../host-benchmark/bench.rs"]
mod bench;
mod reader;
use paste3000_core::{history_query::{ClipboardGroupFilter,ClipboardItemQuery}, ClipboardItemSort,ClipboardKind};
use reader::{DisplayRow, Reader};
use slint::{ComponentHandle, Model, ModelRc, SharedString, Timer, VecModel};
use std::{cell::RefCell, error::Error, rc::Rc, time::Duration};

slint::slint! {
    import { Button, LineEdit, ListView, VerticalBox, HorizontalBox } from "std-widgets.slint";
    export struct RowView { key: string, summary: string, detail: string }
    export struct GroupView { key: string, label: string }
    export component Panel inherits Window {
        title: "Paste3000 Native Read-only Lab";
        width: 430px;
        height: 450px;
        background: #172024;
        in property <[RowView]> rows;
        in property <[GroupView]> groups;
        in-out property <string> query;
        in property <string> status;
        in property <string> selection;
        in property <bool> has-next;
        in property <bool> has-prev;
        callback search(string);
        callback category(string);
        callback group-filter(string);
        callback sort-filter(string);
        callback change-page(int);
        callback choose(string);
        VerticalBox {
            padding: 10px;
            spacing: 4px;
            Text { text: "PASTE3000 / NATIVE LAB"; color: #e8c24b; font-size: 19px; }
            Text { text: "Synthetic database | Read only | No clipboard"; color: #b6c7ce; font-size: 11px; }
            LineEdit {
                placeholder-text: "Search shared SQLite history";
                text <=> root.query;
                edited(value) => { root.search(value); }
            }
            HorizontalBox {
                padding: 0px;
                spacing: 3px;
                Button { text: "All"; clicked => { root.category("all"); } }
                Button { text: "Text"; clicked => { root.category("text"); } }
                Button { text: "Image"; clicked => { root.category("image"); } }
                Button { text: "Files"; clicked => { root.category("files"); } }
                Button { text: "Fav"; clicked => { root.category("fav"); } }
                Button { text: "Pin"; clicked => { root.category("pin"); } }
            }
            HorizontalBox {
                padding: 0px;
                spacing: 4px;
                Button { text: "All groups"; clicked => { root.group-filter(""); } }
                for group in root.groups : Button {
                    text: group.label;
                    clicked => { root.group-filter(group.key); }
                }
            }
            HorizontalBox {
                padding: 0px;
                spacing: 4px;
                Button { text: "Updated"; clicked => { root.sort-filter("updated"); } }
                Button { text: "Created"; clicked => { root.sort-filter("created"); } }
                Button { text: "Uses"; clicked => { root.sort-filter("uses"); } }
            }
            Text { text: root.status; color: #b6c7ce; font-size: 12px; overflow: elide; }
            ListView {
                vertical-stretch: 1;
                for row in root.rows : Rectangle {
                    height: 46px;
                    background: #222e34;
                    border-color: #495b64;
                    border-width: 1px;
                    Text { x: 6px; y: 5px; width: parent.width - 12px; text: row.summary; color: #e3e8e9; overflow: elide; font-size: 14px; }
                    Text { x: 6px; y: 23px; width: parent.width - 12px; text: row.detail; color: #9caeb7; overflow: elide; font-size: 11px; }
                    TouchArea { clicked => { root.choose(row.key); } }
                }
            }
            HorizontalBox {
                padding: 0px;
                spacing: 4px;
                Button { text: "Previous page"; enabled: root.has-prev; clicked => { root.change-page(-1); } }
                Button { text: "Next page"; enabled: root.has-next; clicked => { root.change-page(1); } }
            }
            Text { text: "Selection / list summary (plain text only)"; font-size: 12px; color: #e8c24b; }
            Rectangle {
                height: 42px; border-color: #495b64; border-width: 1px; background: #222e34;
                Text { x: 6px; y: 6px; width: parent.width - 12px; text: root.selection; color: #e3e8e9; overflow: elide; wrap: word-wrap; }
            }
            Text { text: "Prototype only | Made with Slint"; color: #9caeb7; font-size: 11px; }
        }
    }
}

type Runtime=tokio::runtime::Runtime;

fn view(row: DisplayRow)->RowView {
    let kind=match row.kind {ClipboardKind::Text=>"Text",ClipboardKind::Image=>"Image",ClipboardKind::Files=>"Files"};
    let detail=format!("{} | {}{}{}{}",kind,row.created,
        if row.favorite {" | favorite"} else {""},
        if row.pinned {" | pinned"} else {""},
        if row.sensitive {" | masked"} else {""});
    RowView{key:row.id.into(),summary:row.summary.into(),detail:detail.into()}
}
fn render(panel:&Panel,rt:&Runtime,reader:&Reader,q:&ClipboardItemQuery) {
    match rt.block_on(reader.page(q)) {
        Ok(page)=>{
            panel.set_status(format!("{} matches | offset {} | {} rows",page.total,q.offset,page.rows.len()).into());
            panel.set_has_next(page.has_more);
            panel.set_has_prev(q.offset>0);
            panel.set_rows(ModelRc::new(VecModel::from(page.rows.into_iter().map(view).collect::<Vec<_>>() )));
        }
        Err(_)=>{
            // The guest UI deliberately emits no raw SQL or data errors.
            panel.set_status("Fixture query failed".into());
            panel.set_has_next(false);
            panel.set_has_prev(false);
            panel.set_rows(ModelRc::new(VecModel::<RowView>::default()));
        }
    }
    panel.set_selection("No selection".into());
}

fn guest_ui()->Result<(),Box<dyn Error>>{
    let rt=Rc::new(tokio::runtime::Builder::new_multi_thread().enable_all().build()?);
    let reader=Rc::new(rt.block_on(Reader::create(10_000))?);
    let q=Rc::new(RefCell::new(ClipboardItemQuery::default()));
    slint::BackendSelector::new().backend_name("winit".into()).renderer_name("software".into()).select()?;
    let panel=Panel::new()?;
    let groups=rt.block_on(reader.groups())?.into_iter().filter(|g|!g.hidden)
        .map(|g|GroupView{key:g.id.into(),label:g.name.into()}).collect::<Vec<_>>();
    panel.set_groups(ModelRc::new(VecModel::from(groups)));
    render(&panel,&rt,&reader,&q.borrow());

    macro_rules! callback {
        ($method:ident,$arg:ident,$changes:expr) => {{
            let weak=panel.as_weak(); let r=Rc::downgrade(&reader); let rt=rt.clone(); let state=q.clone();
            panel.$method(move |$arg| {
                if let (Some(p),Some(r))=(weak.upgrade(),r.upgrade()) {
                    let mut q=state.borrow_mut();
                    ($changes)(&mut *q,$arg);
                    render(&p,&rt,&r,&q);
                }
            });
        }}
    }
    callback!(on_search,value,|q:&mut ClipboardItemQuery,value:SharedString|{
        q.keyword=Some(value.as_str().chars().take(256).collect()); q.offset=0;
    });
    callback!(on_category,value,|q:&mut ClipboardItemQuery,value:SharedString|{
        q.pinned=(value.as_str()=="pin").then_some(true);
        q.group=Some(match value.as_str() {
            "text"=>ClipboardGroupFilter::Text,"image"=>ClipboardGroupFilter::Image,
            "files"=>ClipboardGroupFilter::Files,"fav"=>ClipboardGroupFilter::Favorite,
            _=>ClipboardGroupFilter::All,
        });
        q.offset=0;
    });
    callback!(on_group_filter,value,|q:&mut ClipboardItemQuery,value:SharedString|{
        q.group_id=(!value.is_empty()).then(||value.to_string());q.offset=0;
    });
    callback!(on_sort_filter,value,|q:&mut ClipboardItemQuery,value:SharedString|{
        q.sort=match value.as_str(){"created"=>ClipboardItemSort::CreatedAt,"uses"=>ClipboardItemSort::UseCount,_=>ClipboardItemSort::UpdatedAt};q.offset=0;
    });
    callback!(on_change_page,delta,|q:&mut ClipboardItemQuery,delta:i32|{
        q.offset=(q.offset+q.limit*(delta.clamp(-1,1) as i64)).clamp(0,20_000);
    });
    {
        let weak=panel.as_weak();let r=Rc::downgrade(&reader);let rt=rt.clone();
        panel.on_choose(move |id|{
            if let (Some(p),Some(r))=(weak.upgrade(),r.upgrade()){
                // Restrict selection to the displayed page, never arbitrary ID input.
                let rows=p.get_rows();
                let known=(0..rows.row_count()).any(|i|rows.row_data(i).is_some_and(|v|v.key==id));
                if known {
                    let summary=rt.block_on(r.find(id.as_str())).ok().flatten()
                        .map(|row|row.summary).unwrap_or_else(||"Summary unavailable".into());
                    p.set_selection(summary.into());
                }
            }
        });
    }
    panel.show()?;
    let weak=panel.as_weak();
    Timer::single_shot(Duration::from_millis(800),move ||{
        let p=weak.upgrade().expect("panel");
        assert_eq!(p.get_rows().row_count(),20);
        assert_eq!(p.get_groups().row_count(),1);
        assert!(p.get_status().as_str().contains("10000 matches"));
        p.invoke_change_page(1);
        assert!(p.get_status().as_str().contains("offset 20"));
        p.invoke_search("needle".into());
        assert!(p.get_status().as_str().contains("1429 matches"));
        p.invoke_group_filter("visible".into());
        assert!(p.get_status().as_str().contains("477 matches"));
        let first=p.get_rows().row_data(0).expect("filtered row");
        p.invoke_choose(first.key);
        assert!(!p.get_selection().is_empty());
        assert!(!p.get_selection().as_str().contains("RAW-FIXTURE-"));
        // The final screenshot shows populated default state.
        p.invoke_group_filter("".into());
        p.invoke_search("".into());
        p.set_query("".into());
        assert_eq!(p.get_rows().row_count(),20);
        let actual=p.get_rows().row_data(0).expect("default row");
        p.invoke_choose(actual.key);
        println!("PASS UI callbacks page search group summary; SCREENSHOT_READY");
        use std::io::Write;
        std::io::stdout().flush().unwrap();
    });
    Timer::single_shot(Duration::from_secs(12),||slint::quit_event_loop().expect("quit"));
    slint::run_event_loop_until_quit()?;
    drop(panel);
    // Slint may keep callback closures alive beyond the panel handle. They hold
    // only Weak<Reader>, so the session has exclusive ownership after UI exit.
    let owned=Rc::try_unwrap(reader).map_err(|_|"reader still held by UI")?;
    rt.block_on(owned.finish())?;
    println!("PASS UI readonly fixture bytes unchanged");
    Ok(())
}

fn main()->Result<(),Box<dyn Error>>{
    #[cfg(windows)]
    let started = std::time::Instant::now();
    reader::require_guest()?;
    let args=std::env::args().skip(1).collect::<Vec<_>>();
    match args.as_slice(){
        [mode] if mode=="--guest-contract"=>{
            tokio::runtime::Builder::new_multi_thread().enable_all().build()?.block_on(reader::contract())
        }
        [mode] if mode=="--guest-ui"=>guest_ui(),
        #[cfg(windows)]
        [mode] if mode=="--guest-capture" || mode=="--guest-capture-soak" => {
            capture::run(started, mode=="--guest-capture-soak")
        }
        #[cfg(windows)]
        [mode] if mode=="--guest-interaction" => capture::interact(),
        #[cfg(windows)]
        [mode] if mode=="--guest-existing" => capture::existing(started),
        #[cfg(windows)]
        [mode] if mode=="--guest-resident" => capture::resident(),
        #[cfg(windows)]
        [mode] if mode=="--guest-pair-seed" => capture::seed_pair(),
        #[cfg(windows)]
        [mode] if mode=="--guest-pair" || mode=="--guest-pair-soak" => capture::paired(started),
        #[cfg(windows)]
        [mode] if mode=="--guest-editor-child" => guest_editor::peer::run(),
        #[cfg(windows)]
        [mode] if mode.starts_with("--guest-publish-") => {
            use guest_formats::Format;
            let format = match mode.as_str() {
                "--guest-publish-html" => Format::Html,
                "--guest-publish-rtf" => Format::Rtf,
                "--guest-publish-image" => Format::Image,
                "--guest-publish-file" => Format::File,
                _ => return Err("unexpected synthetic format".into()),
            };
            guest_clipboard::publish_fixture(format)
        }
        _=>Err("expected one explicit guest mode; no path argument accepted".into()),
    }
}
