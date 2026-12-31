//! Linux: what goes over D-Bus. The tray icon, the theme of the desktop, and waking up from sleep. Each part is optional:
//! without it the island works all the same.

use super::system::send;
use super::{Item, Signal};
use std::sync::{Mutex, PoisonError};
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::OwnedValue;

/// What the desktop asks for. Read in the background, because D-Bus can be slow to answer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wishes {
    pub dark: bool,
    pub accent: Option<(u8, u8, u8)>,
    pub calm: bool,
}
static WISHES: Mutex<Wishes> = Mutex::new(Wishes { dark: true, accent: None, calm: false });

pub fn wishes() -> Wishes {
    *WISHES.lock().unwrap_or_else(PoisonError::into_inner)
}

const LOOK: &str = "org.freedesktop.appearance";
const GNOME: &str = "org.gnome.desktop.interface";

fn portal(bus: &Connection) -> zbus::Result<Proxy<'static>> {
    let (name, path) = ("org.freedesktop.portal.Desktop", "/org/freedesktop/portal/desktop");
    Proxy::new(bus, name, path, "org.freedesktop.portal.Settings")
}

fn read_wishes(portal: &Proxy) -> Wishes {
    let read = |space: &str, key: &str| portal.call::<_, _, OwnedValue>("ReadOne", &(space, key)).ok();
    let accent = read(LOOK, "accent-color").and_then(|v| <(f64, f64, f64)>::try_from(v).ok());
    let part = |v: f64| (v * 255.0).round() as u8;
    Wishes {
        // 1 is dark, 2 is light, and 0 is no wish: then the island keeps its own look, which is dark.
        dark: read(LOOK, "color-scheme").and_then(|v| u32::try_from(v).ok()) != Some(2),
        accent: accent
            .filter(|c| [c.0, c.1, c.2].iter().all(|v| (0.0..=1.0).contains(v)))
            .map(|c| (part(c.0), part(c.1), part(c.2))),
        calm: read(GNOME, "enable-animations").and_then(|v| bool::try_from(v).ok()) == Some(false),
    }
}

/// Follows the theme and the sleep of the PC, each in its own sleeping thread. Without a portal the island stays dark.
pub fn watch() {
    std::thread::spawn(|| -> zbus::Result<()> {
        let bus = Connection::session()?;
        let portal = portal(&bus)?;
        let changes = portal.receive_signal("SettingChanged")?;
        let look = || {
            let new = read_wishes(&portal);
            let old = std::mem::replace(&mut *WISHES.lock().unwrap_or_else(PoisonError::into_inner), new);
            if old != new {
                send(Signal::Theme);
            }
        };
        look();
        for change in changes {
            if change.body().deserialize::<(String, String, OwnedValue)>().is_ok_and(|c| c.0 == LOOK || c.0 == GNOME) {
                look();
            }
        }
        Ok(())
    });
    std::thread::spawn(|| -> zbus::Result<()> {
        let bus = Connection::system()?;
        let (name, path) = ("org.freedesktop.login1", "/org/freedesktop/login1");
        let login = Proxy::new(&bus, name, path, "org.freedesktop.login1.Manager")?;
        for m in login.receive_signal("PrepareForSleep")? {
            if m.body().deserialize::<bool>().is_ok_and(|asleep| !asleep) {
                send(Signal::Woke);
            }
        }
        Ok(())
    });
}

// ---- The tray icon

#[derive(Default)]
struct Icon {
    items: Vec<Item>,
    tip: String,
}

impl ksni::Tray for Icon {
    fn id(&self) -> String {
        "message-island".into()
    }
    fn title(&self) -> String {
        "Message Island".into()
    }
    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        [22, 32, 48]
            .map(|size| {
                let mut data = crate::icon::tray(size);
                data.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p.rotate_right(1)); // alpha comes first here
                ksni::Icon { width: size as i32, height: size as i32, data }
            })
            .to_vec()
    }
    fn tool_tip(&self) -> ksni::ToolTip {
        let (title, description) = self.tip.split_once('\n').unwrap_or((&self.tip, ""));
        ksni::ToolTip { title: title.into(), description: description.into(), ..Default::default() }
    }
    fn activate(&mut self, _: i32, _: i32) {
        send(Signal::OpenList);
    }
    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::{CheckmarkItem, RadioGroup, RadioItem, StandardItem, SubMenu};
        let pick = |id: u32| Box::new(move |_: &mut Self| send(Signal::Menu(id)));
        self.items
            .iter()
            .map(|item| match item {
                Item::Line => ksni::MenuItem::Separator,
                Item::Entry { id, label, .. } => {
                    StandardItem { label: label.clone(), activate: pick(*id), ..Default::default() }.into()
                }
                Item::Tick { id, label, on } => {
                    CheckmarkItem { label: label.clone(), checked: *on, activate: pick(*id), ..Default::default() }
                        .into()
                }
                Item::Choice { label, options } => {
                    let ids: Vec<u32> = options.iter().map(|o| o.0).collect();
                    let group = RadioGroup {
                        selected: options.iter().position(|o| o.2).unwrap_or(0),
                        select: Box::new(move |_: &mut Self, i| {
                            if let Some(id) = ids.get(i) {
                                send(Signal::Menu(*id));
                            }
                        }),
                        options: options
                            .iter()
                            .map(|o| RadioItem { label: o.1.clone(), ..Default::default() })
                            .collect(),
                    };
                    SubMenu { label: label.clone(), submenu: vec![group.into()], ..Default::default() }.into()
                }
            })
            .collect()
    }
}

/// Hands changes to the thread that owns the tray icon.
pub struct Tray(std::sync::mpsc::Sender<(Vec<Item>, String)>);

impl Tray {
    pub fn open() -> Self {
        let (to, from) = std::sync::mpsc::channel::<(Vec<Item>, String)>();
        std::thread::spawn(move || {
            use ksni::blocking::TrayMethods;
            // The tray can start after the island, so don't give up when there is none yet.
            let Ok(tray) = Icon::default().assume_sni_available(true).spawn() else { return };
            for (items, tip) in from {
                tray.update(|b| (b.items, b.tip) = (items, tip));
            }
        });
        Self(to)
    }
    pub fn show(&self, items: Vec<Item>, tip: String) {
        let _ = self.0.send((items, tip));
    }
}
