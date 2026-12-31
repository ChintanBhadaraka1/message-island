//! Item 1.3 of PLAN.md: sends made-up toasts on Windows and measures which signal tells about them first.
//! Not part of the app. GitHub runs it with .github/workflows/probe.yml.
use std::sync::{Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant};
use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::Management::*;
use windows::UI::Notifications::*;
use windows::Win32::Foundation::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PWSTR};

static START: OnceLock<Instant> = OnceLock::new();
static LOG: Mutex<Vec<(f64, String)>> = Mutex::new(Vec::new());
fn now() -> f64 {
    START.get_or_init(Instant::now).elapsed().as_secs_f64() * 1000.0
}
fn log(what: String) {
    let t = now();
    LOG.lock().unwrap().push((t, what));
}

unsafe extern "system" fn hook(_: HWINEVENTHOOK, event: u32, hwnd: HWND, object: i32, _: i32, _: u32, _: u32) {
    let t = now();
    if object != 0 {
        return;
    }
    unsafe {
        let mut class = [0u16; 128];
        let n = GetClassNameW(hwnd, &mut class) as usize;
        let mut title = [0u16; 128];
        let m = GetWindowTextW(hwnd, &mut title) as usize;
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let mut exe = String::new();
        if let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            let mut path = [0u16; 512];
            let mut len = 512;
            let _ = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(path.as_mut_ptr()), &mut len);
            let _ = CloseHandle(p);
            exe = String::from_utf16_lossy(&path[..len as usize]).rsplit('\\').next().unwrap_or("").into();
        }
        let name = match event {
            0x8000 => "CREATE",
            0x8002 => "SHOW",
            0x8003 => "HIDE",
            0x8017 => "CLOAKED",
            0x8018 => "UNCLOAKED",
            _ => return,
        };
        let line = format!(
            "hook {name} class={} title={:?} exe={exe}",
            String::from_utf16_lossy(&class[..n]),
            String::from_utf16_lossy(&title[..m])
        );
        LOG.lock().unwrap().push((t, line));
    }
}

fn set(path: &str, name: &str, value: &str, dword: bool) {
    let kind = if dword { "REG_DWORD" } else { "REG_SZ" };
    let out = std::process::Command::new("reg").args(["add", path, "/v", name, "/t", kind, "/d", value, "/f"]).output();
    println!("reg {name}: {}", out.is_ok_and(|o| o.status.success()));
}

fn send(aumid: &str, texts: &[&str], attribution: Option<&str>, tag: &str) -> windows::core::Result<()> {
    let scenario = if tag == "alarm" { " scenario=\"alarm\"" } else if tag == "call" { " scenario=\"incomingCall\"" } else { "" };
    let mut xml = format!("<toast{scenario}><visual><binding template=\"ToastGeneric\">");
    for t in texts {
        xml += &format!("<text>{t}</text>");
    }
    if let Some(a) = attribution {
        xml += &format!("<text placement=\"attribution\">{a}</text>");
    }
    xml += "</binding></visual><actions><action content=\"OK\" arguments=\"ok\"/></actions><audio silent=\"true\"/></toast>";
    let doc = XmlDocument::new()?;
    doc.LoadXml(&HSTRING::from(xml))?;
    let toast = ToastNotification::CreateToastNotification(&doc)?;
    if !tag.is_empty() {
        toast.SetTag(&HSTRING::from(tag))?;
    }
    let notifier = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(aumid))?;
    println!("notifier setting for {aumid}: {:?}", notifier.Setting());
    toast.Failed(&TypedEventHandler::new(|_, a: windows::core::Ref<ToastFailedEventArgs>| {
        log(format!("toast failed {:?}", a.as_ref().map(|a| a.ErrorCode())));
        Ok(())
    }))?;
    log(format!("SENT {}", texts.join(" | ")));
    notifier.Show(&toast)
}

fn key_time(k: &str) -> String {
    let out = std::process::Command::new("reg").args(["query", k, "/s"]).output().unwrap();
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Told by Windows when anything below the notification settings changes. Windows notes the time of the last notification there.
fn watch_registry() {
    use windows::Win32::System::Registry::*;
    std::thread::spawn(|| unsafe {
        let mut key = HKEY::default();
        let path = HSTRING::from("Software\\Microsoft\\Windows\\CurrentVersion\\Notifications\\Settings");
        let r = RegOpenKeyExW(HKEY_CURRENT_USER, &path, None, KEY_NOTIFY | KEY_READ, &mut key);
        println!("registry watch: {r:?}");
        loop {
            let what = REG_NOTIFY_CHANGE_LAST_SET | REG_NOTIFY_CHANGE_NAME;
            let r = RegNotifyChangeKeyValue(key, true, what, None, false);
            if r.is_err() {
                return log(format!("registry watch ended {r:?}"));
            }
            log("REGISTRY change".into());
        }
    });
}

fn describe(n: &UserNotification) -> windows::core::Result<String> {
    let app = n.AppInfo().and_then(|a| Ok((a.AppUserModelId()?.to_string(), a.DisplayInfo()?.DisplayName()?.to_string())));
    let mut texts = Vec::new();
    for b in n.Notification()?.Visual()?.Bindings()? {
        for t in b.GetTextElements()? {
            texts.push(t.Text()?.to_string());
        }
    }
    Ok(format!("id={} app={app:?} time={} texts={texts:?}", n.Id()?, n.CreationTime()?.UniversalTime))
}

fn main() -> windows::core::Result<()> {
    now();
    let teams = "MSTeams_8wekyb3d8bbwe!MSTeams";
    for (id, name) in [(teams, "Microsoft Teams"), ("MSEdge", "Microsoft Edge")] {
        set(&format!("HKCU\\Software\\Classes\\AppUserModelId\\{id}"), "DisplayName", name, false);
    }
    let listener = UserNotificationListener::Current()?;
    if std::env::args().any(|a| a == "status") {
        let list = listener.GetNotificationsAsync(NotificationKinds::Toast).and_then(|a| a.join()).and_then(|l| l.Size());
        println!("  child: status {:?}, list {list:?}", listener.GetAccessStatus());
        return Ok(());
    }
    let child = || {
        let me = std::env::current_exe().unwrap();
        let out = std::process::Command::new(me).arg("status").output().unwrap();
        println!("{}", String::from_utf8_lossy(&out.stdout));
    };
    if listener.GetAccessStatus()? != UserNotificationListenerAccessStatus::Allowed {
        for hive in ["HKCU", "HKLM"] {
            let store = format!("{hive}\\Software\\Microsoft\\Windows\\CurrentVersion\\CapabilityAccessManager\\ConsentStore\\userNotificationListener");
            println!("{}", key_time(&store));
            set(&store, "Value", "Allow", false);
            child();
            set(&format!("{store}\\NonPackaged"), "Value", "Allow", false);
            child();
        }
    }
    println!("status before: {:?}", listener.GetAccessStatus());
    println!("request: {:?}", listener.RequestAccessAsync().and_then(|a| a.join()));
    println!("status after: {:?}", listener.GetAccessStatus());
    let changed = listener.NotificationChanged(&TypedEventHandler::new(|_, _| {
        log("NotificationChanged event".into());
        Ok(())
    }));
    println!("NotificationChanged: {changed:?}");

    watch_registry();
    std::thread::spawn(|| unsafe {
        for (a, b) in [(0x8000, 0x8003), (0x8017, 0x8018)] {
            let h = SetWinEventHook(a, b, None, Some(hook), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
            println!("hook {a:x}: {}", !h.is_invalid());
        }
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            DispatchMessageW(&m);
        }
    });
    std::thread::spawn(|| unsafe {
        let dir = format!("{}\\Microsoft\\Windows\\Notifications", std::env::var("LOCALAPPDATA").unwrap());
        for f in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            println!("folder: {:?}", f.file_name());
        }
        let share = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
        let h = CreateFileW(&HSTRING::from(&dir), FILE_LIST_DIRECTORY.0, share, None, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, None);
        let Ok(h) = h else { return println!("folder watch: {h:?}") };
        let mut buffer = [0u32; 1024];
        loop {
            let mut got = 0;
            let what = FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_SIZE | FILE_NOTIFY_CHANGE_FILE_NAME;
            let r = ReadDirectoryChangesW(h, buffer.as_mut_ptr().cast(), 4096, false, what, Some(&mut got), None, None);
            if r.is_err() {
                return println!("folder watch ended: {r:?}");
            }
            let bytes = std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>(), 4096);
            let len = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
            let name: Vec<u16> = bytes[12..12 + len.min(200)].chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            log(format!("folder change {}", String::from_utf16_lossy(&name)));
        }
    });
    let (stop, stopped) = mpsc::channel::<()>();
    let poll = std::thread::spawn(move || {
        let l = UserNotificationListener::Current().unwrap();
        let mut errors = 0;
        let mut seen = std::collections::HashSet::new();
        let mut times = Vec::new();
        while stopped.try_recv().is_err() {
            let t = Instant::now();
            match l.GetNotificationsAsync(NotificationKinds::Toast).and_then(|a| a.join()) {
                Ok(list) => {
                    times.push(t.elapsed().as_secs_f64() * 1000.0);
                    for n in list {
                        let key = (n.Id().unwrap_or(0), n.CreationTime().map(|c| c.UniversalTime).unwrap_or(0));
                        if seen.insert(key) {
                            log(format!("LIST {}", describe(&n).unwrap_or_else(|e| format!("{e:?}"))));
                        }
                    }
                }
                Err(e) => {
                    errors += 1;
                    if errors < 4 {
                        log(format!("list error {e:?}"));
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        times.push(0.0);
        times.sort_by(f64::total_cmp);
        println!("list calls {}: median {:.2} ms, slowest {:.1} ms", times.len(), times[times.len() / 2], times[times.len() - 1]);
    });
    std::thread::sleep(Duration::from_secs(2));
    let settings = |id: &str| format!("HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Notifications\\Settings\\{id}");
    println!("send: {:?}", send(teams, &["Asha Rao", "Lunch at one?"], None, ""));
    std::thread::sleep(Duration::from_secs(4));
    println!("send: {:?}", send("MSEdge", &["Ben Ito", "Slides are ready"], Some("teams.microsoft.com"), ""));
    std::thread::sleep(Duration::from_secs(4));
    println!("send: {:?}", send(teams, &["Asha Rao", "alarm"], None, "alarm"));
    std::thread::sleep(Duration::from_secs(6));
    println!("send: {:?}", send(teams, &["Asha Rao", "call"], None, "call"));
    std::thread::sleep(Duration::from_secs(6));
    println!("settings: {}", key_time(&settings(teams)));
    for i in 0..5 {
        println!("send: {:?}", send(teams, &["Asha Rao", &format!("quick {i}")], None, ""));
        std::thread::sleep(Duration::from_millis(100));
    }
    std::thread::sleep(Duration::from_secs(10));
    set(&settings(teams), "ShowBanner", "0", true);
    std::thread::sleep(Duration::from_secs(1));
    log("--- banners off".into());
    println!("send: {:?}", send(teams, &["Asha Rao", "no banner"], None, ""));
    std::thread::sleep(Duration::from_secs(4));
    if let Ok(list) = listener.GetNotificationsAsync(NotificationKinds::Toast).and_then(|a| a.join())
        && let Some(n) = list.into_iter().next()
    {
        log(format!("--- remove {:?}: {:?}", n.Id(), listener.RemoveNotification(n.Id()?)));
        std::thread::sleep(Duration::from_secs(1));
        let left = listener.GetNotificationsAsync(NotificationKinds::Toast)?.join()?;
        log(format!("left {}", left.Size()?));
    }
    // Access taken away
    let store = "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\CapabilityAccessManager\\ConsentStore\\userNotificationListener";
    let show = std::process::Command::new("reg").args(["query", store, "/s"]).output().unwrap();
    println!("consent: {}", String::from_utf8_lossy(&show.stdout));
    for (path, name) in [(format!("{store}\\NonPackaged"), "desktop apps"), (store.to_string(), "all")] {
        set(&path, "Value", "Deny", false);
        std::thread::sleep(Duration::from_secs(1));
        let list = listener.GetNotificationsAsync(NotificationKinds::Toast).and_then(|a| a.join()).and_then(|l| l.Size());
        println!("denied for {name}: status {:?}, list {list:?}", listener.GetAccessStatus());
        child();
        println!("request again: {:?}", listener.RequestAccessAsync().and_then(|a| a.join()));
        set(&path, "Value", "Allow", false);
        std::thread::sleep(Duration::from_secs(1));
        println!("allowed again: {:?}", listener.GetAccessStatus());
    }
    let _ = stop.send(());
    let _ = poll.join();
    let mut state = Default::default();
    println!("full screen state: {:?}", unsafe {
        windows::Win32::UI::Shell::SHQueryUserNotificationState().inspect(|s| state = *s)
    });
    let log = LOG.lock().unwrap();
    let mut sent = 0.0;
    for (t, what) in log.iter() {
        if what.starts_with("SENT") {
            sent = *t;
        }
        println!("{t:9.1} +{:7.1} {what}", t - sent);
    }
    Ok(())
}
