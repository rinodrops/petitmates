//! The library uses the system web view in a separate instance of this binary.
//! Only the running pet engine can accept a switch. Its pipe closes the library on exit.
use super::{Library, Result, centimeters, thumbnail};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::{self, BufRead, Write},
    process::{Child, Command, Stdio},
    sync::mpsc,
};
use tao::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder},
    window::WindowBuilder,
};

#[derive(Default)]
pub struct LibraryWindow {
    child: Option<Child>,
    requests: Option<mpsc::Receiver<String>>,
}
impl LibraryWindow {
    pub fn open(&mut self, lang: &str) -> Result<()> {
        self.open_panel(lang, "--cage-library")
    }
    pub(crate) fn open_panel(&mut self, lang: &str, flag: &str) -> Result<()> {
        self.launch(lang, flag, &[])
    }
    pub(crate) fn open_editor(&mut self, lang: &str, x: i32, y: i32) -> Result<()> {
        self.launch(lang, "--vivarium-editor", &[x.to_string(), y.to_string()])
    }
    pub(crate) fn running(&mut self) -> bool {
        self.child
            .as_mut()
            .is_some_and(|child| matches!(child.try_wait(), Ok(None)))
    }
    fn launch(&mut self, lang: &str, flag: &str, args: &[String]) -> Result<()> {
        if let Some(child) = &mut self.child {
            if child.try_wait()?.is_none() {
                return self.send(&json!({"focus":true}));
            }
        }
        let mut child = Command::new(std::env::current_exe()?)
            .arg(flag)
            .arg(lang)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let output = child.stdout.take().unwrap();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for line in io::BufReader::new(output)
                .lines()
                .map_while(std::result::Result::ok)
            {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        self.requests = Some(rx);
        self.child = Some(child);
        Ok(())
    }
    pub fn requested(&self) -> Option<u64> {
        self.request_line()?.parse().ok()
    }
    pub(crate) fn request_line(&self) -> Option<String> {
        self.requests.as_ref()?.try_recv().ok()
    }
    pub fn reply(&mut self, result: Result<()>) {
        let _ = self.send(&match result {
            Ok(()) => json!({"switched":true}),
            Err(e) => json!({"error":e.to_string()}),
        });
    }
    pub(crate) fn send(&mut self, value: &Value) -> Result<()> {
        let pipe = self
            .child
            .as_mut()
            .and_then(|c| c.stdin.as_mut())
            .ok_or_else(|| io::Error::other("Library window closed"))?;
        writeln!(pipe, "{value}")
    }
}
#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "lowercase")]
enum Request {
    Ready,
    Templates,
    Switch {
        id: u64,
    },
    Create {
        name: String,
        habitat: super::Habitat,
        width: u32,
        height: u32,
        copy: Option<u64>,
    },
    Move {
        from: u64,
        to: u64,
        width: Option<u32>,
    },
}
enum Message {
    Ui(String),
    Parent(Value),
    Close,
}
struct Cards {
    parts: super::super::PartCatalog,
    images: HashMap<u64, (std::time::SystemTime, u32, u32, String)>,
}
impl Cards {
    fn snapshot(&mut self) -> Result<Value> {
        let lib = Library::read()?;
        let mut cards = Vec::new();
        for c in lib.cages {
            let stamp = std::fs::metadata(c.path()?)?.modified()?;
            let entry = self
                .images
                .entry(c.id)
                .or_insert_with(|| (std::time::UNIX_EPOCH, 0, 0, String::new()));
            if entry.0 != stamp || entry.1 != c.width || entry.2 != c.height {
                *entry = (
                    stamp,
                    c.width,
                    c.height,
                    thumbnail(
                        c.width,
                        c.height,
                        &c.back,
                        &std::fs::read_to_string(c.path()?)?,
                        &self.parts,
                    )?,
                );
            }
            cards.push(json!({"id":c.id,"name":c.name,"habitat":c.habitat,"w":centimeters(c.width),"h":centimeters(c.height),"image":entry.3}));
        }
        Ok(json!({"cages":cards,"active":lib.active}))
    }
    fn handle(&mut self, request: Request) -> Result<Value> {
        match request {
            Request::Ready => self.snapshot(),
            Request::Templates => {
                use super::Habitat;
                let mut templates = Vec::new();
                for habitat in [Habitat::Pond, Habitat::Dry, Habitat::Shelters, Habitat::Branches] {
                    let width = if habitat == Habitat::Branches { 960 } else { 1280 };
                    let image = thumbnail(width, 480, &Default::default(), habitat.builtin(), &self.parts)?;
                    templates.push(json!({"habitat":habitat,"image":image}));
                }
                Ok(json!({"templates":templates}))
            }
            Request::Move { from, to, width } => {
                super::store(|lib| lib.reorder(from, to, width), true)?;
                let mut view = self.snapshot()?;
                view["selected"] = json!(from);
                Ok(view)
            }
            Request::Create {
                name,
                habitat,
                width,
                height,
                copy,
            } => {
                let id = Library::create(name, habitat, width, height, copy)?;
                let mut view = self.snapshot()?;
                view["created"] = json!(id);
                Ok(view)
            }
            Request::Switch { id } => {
                writeln!(io::stdout().lock(), "{id}")?;
                Ok(Value::Null)
            }
        }
    }
}
pub fn run(lang: &str, mode: &str) -> std::result::Result<(), Box<dyn std::error::Error>> {
    let sync = mode == "--sync-status";
    let editor = mode == "--vivarium-editor";
    let events = EventLoopBuilder::<Message>::with_user_event().build();
    let ja = lang == "ja";
    let builder = WindowBuilder::new()
        .with_title(if editor {
            if ja { "インスペクター" } else { "Inspector" }
        } else if sync {
            if ja { "同期状況" } else { "Sync Status" }
        } else if ja {
            "ケージ一覧"
        } else {
            "Vivarium Library"
        })
        .with_inner_size(LogicalSize::new(900., 550.))
        .with_min_inner_size(LogicalSize::new(480., 360.));
    #[cfg(target_os = "macos")]
    let builder = {
        use tao::platform::macos::WindowBuilderExtMacOS;
        let inset = if editor { 18. } else { 25. };
        builder
            .with_traffic_light_inset(tao::dpi::LogicalPosition::new(15., inset))
            .with_titlebar_transparent(true)
            .with_title_hidden(true)
            .with_fullsize_content_view(true)
    };
    let builder = if editor {
        let coords = std::env::args()
            .skip(3)
            .filter_map(|a| a.parse::<i32>().ok())
            .collect::<Vec<_>>();
        use crate::vivarium::editor::{HEIGHT, WIDTH};
        let title = if cfg!(target_os = "macos") { 36. } else { 0. };
        let size = LogicalSize::new(WIDTH, HEIGHT + title);
        let builder = builder
            .with_inner_size(size)
            .with_min_inner_size(size)
            .with_resizable(false)
            .with_always_on_top(true);
        if let [x, y] = coords.as_slice() {
            #[cfg(windows)]
            let pos = tao::dpi::PhysicalPosition::new(*x, *y);
            #[cfg(target_os = "macos")]
            let pos = tao::dpi::LogicalPosition::new(*x as f64, *y as f64);
            builder.with_position(pos)
        } else {
            builder
        }
    } else {
        builder
    };
    let window = builder.build(&events)?;
    let proxy = events.create_proxy();
    let mut context = wry::WebContext::new(Some(super::directory()?.join(if editor {
        "editor-webview"
    } else if sync {
        "sync-webview"
    } else {
        "webview"
    })));
    // WebView2 may give NavigateToString an encoded data URI. Only the initial
    // navigation, supplied directly by this executable, is needed.
    let initial_navigation = std::cell::Cell::new(true);
    let web = wry::WebViewBuilder::new_with_web_context(&mut context)
        .with_initialization_script(if ja {
            "window.japanese=true"
        } else {
            "window.japanese=false"
        })
        .with_html(if editor {
            include_str!("editor.html")
        } else if sync {
            include_str!("../../device_sync/status.html")
        } else {
            include_str!("window.html")
        })
        .with_navigation_handler(move |_| initial_navigation.replace(false))
        .with_ipc_handler(move |message| {
            let _ = proxy.send_event(Message::Ui(message.body().clone()));
        })
        .build(&window)?;
    let proxy = events.create_proxy();
    std::thread::spawn(move || {
        for line in io::stdin().lock().lines().map_while(std::result::Result::ok) {
            if let Ok(v) = serde_json::from_str(&line) {
                if proxy.send_event(Message::Parent(v)).is_err() {
                    return;
                }
            }
        }
        let _ = proxy.send_event(Message::Close);
    });
    let mut cards = Cards {
        parts: if sync || editor {
            Default::default()
        } else {
            super::super::load_part_catalog()
        },
        images: HashMap::new(),
    };
    let thumbnails = editor.then(|| {
        // Decoding a background must not block panel events or the parent's pipe.
        let proxy = events.create_proxy();
        let (tx, rx) = mpsc::channel::<String>();
        std::thread::spawn(move || {
            let mut sent = std::collections::HashSet::new();
            for id in rx {
                if sent.insert(id.clone())
                    && let Some(src) = editor_image(&id)
                {
                    let image = json!({"thumbnail": id, "src": src});
                    if proxy.send_event(Message::Parent(image)).is_err() {
                        break;
                    }
                }
            }
        });
        tx
    });
    events.run(move |event, _, flow| {
        *flow = ControlFlow::Wait;
        let response: Result<Value> = match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            }
            | Event::UserEvent(Message::Close) => {
                *flow = ControlFlow::Exit;
                return;
            }
            Event::UserEvent(Message::Parent(v)) if v["focus"] == true => {
                window.set_minimized(false);
                window.set_focus();
                if sync || editor {
                    Ok(Value::Null)
                } else {
                    cards.snapshot()
                }
            }
            Event::UserEvent(Message::Parent(v)) if v["switched"] == true => cards.snapshot(),
            Event::UserEvent(Message::Parent(v)) if editor => {
                if let (Some(tx), Some(page)) = (&thumbnails, v["cards"].as_array()) {
                    for id in page
                        .iter()
                        .chain(v.get("selection"))
                        .filter_map(|card| card["id"].as_str())
                        .filter(|id| !id.is_empty())
                    {
                        let _ = tx.send(id.to_owned());
                    }
                }
                Ok(v)
            }
            Event::UserEvent(Message::Parent(v)) => Ok(v),
            Event::UserEvent(Message::Ui(s)) if sync || editor => {
                writeln!(io::stdout().lock(), "{s}").map(|_| Value::Null)
            }
            Event::UserEvent(Message::Ui(s)) => serde_json::from_str(&s)
                .map_err(io::Error::other)
                .and_then(|r| cards.handle(r)),
            _ => return,
        };
        let value = response.unwrap_or_else(|e| json!({"error":e.to_string()}));
        if !value.is_null() {
            let _ = web.evaluate_script(&format!("window.updateLibrary({value})"));
        }
    })
}

fn editor_image(id: &str) -> Option<String> {
    use crate::vivarium::{backdrops, edit, editor, layout};
    // The child only decodes thumbnails for the visible page, once per session.
    let image = if let Some(bg) = backdrops::ALL.iter().find(|bg| bg.id == id) {
        image::load_from_memory(bg.jpeg?)
            .ok()?
            .resize_to_fill(408, 272, image::imageops::FilterType::Triangle)
            .to_rgba8()
    } else {
        let front = edit::facade(id);
        let parts = layout::load_parts(|part| part == id || Some(part) == front);
        editor::art(&parts, id)?
    };
    super::png_url(&image, image.width(), image.height()).ok()
}
