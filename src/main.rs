//! SDY Voz para PC
//!
//! - Escuta a tecla do radio em qualquer janela (inclusive com o Minecraft na frente)
//!   e avisa o site da voz por um WebSocket local (127.0.0.1:47823).
//! - So o site oficial (https://sdy-voz.shardweb.app) pode conectar, e ele so recebe
//!   a tecla escolhida para o radio. Nenhuma outra tecla sai do programa.
//! - Registra o link sdyvoz:// para o site abrir o app direto.
//! - Abre a voz numa janela de app (Edge em modo app, perfil separado).
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::io::ErrorKind;
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

const PORT: u16 = 47823;
const SITE: &str = "https://sdy-voz.shardweb.app";
const VERSION: &str = env!("CARGO_PKG_VERSION");
const DEFAULT_BIND: u32 = 0x56; // V

struct Shared {
    bind: AtomicU32,
    capture: AtomicBool,
    down: AtomicBool,
    clients: Mutex<Vec<mpsc::Sender<String>>>,
}

static SHARED: OnceLock<Shared> = OnceLock::new();
fn shared() -> &'static Shared {
    SHARED.get_or_init(|| Shared {
        bind: AtomicU32::new(load_bind()),
        capture: AtomicBool::new(false),
        down: AtomicBool::new(false),
        clients: Mutex::new(Vec::new()),
    })
}

fn data_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let d = base.join("SDYVoz");
    let _ = std::fs::create_dir_all(&d);
    d
}

fn load_bind() -> u32 {
    std::fs::read_to_string(data_dir().join("tecla.txt"))
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(DEFAULT_BIND)
}

fn save_bind(vk: u32) {
    let _ = std::fs::write(data_dir().join("tecla.txt"), vk.to_string());
}

fn broadcast(msg: String) {
    if let Ok(mut list) = shared().clients.lock() {
        list.retain(|tx| tx.send(msg.clone()).is_ok());
    }
}

/// Chamado pelo hook para cada tecla/botao. Nunca bloqueia a tecla para o jogo.
fn on_input(vk: u32, down: bool) {
    let s = shared();
    if down && s.capture.swap(false, Ordering::SeqCst) {
        if vk == 0x1B {
            broadcast(format!("{{\"t\":\"captured\",\"vk\":{},\"cancel\":true}}", s.bind.load(Ordering::SeqCst)));
        } else {
            s.bind.store(vk, Ordering::SeqCst);
            s.down.store(false, Ordering::SeqCst);
            save_bind(vk);
            broadcast(format!("{{\"t\":\"captured\",\"vk\":{}}}", vk));
        }
        return;
    }
    if vk == s.bind.load(Ordering::SeqCst) {
        let prev = s.down.swap(down, Ordering::SeqCst);
        if prev != down {
            broadcast(format!("{{\"t\":\"ptt\",\"down\":{}}}", down));
        }
    }
}

// ---------------- servidor local para o site ----------------

fn serve(listener: TcpListener) {
    for stream in listener.incoming().flatten() {
        std::thread::spawn(move || handle_client(stream));
    }
}

fn handle_client(stream: TcpStream) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let check = |req: &tungstenite::handshake::server::Request, resp: tungstenite::handshake::server::Response| {
        let origin = req.headers().get("origin").and_then(|v| v.to_str().ok()).unwrap_or("");
        if origin == SITE {
            Ok(resp)
        } else {
            let mut r = tungstenite::handshake::server::ErrorResponse::new(Some("origem nao permitida".to_string()));
            *r.status_mut() = tungstenite::http::StatusCode::FORBIDDEN;
            Err(r)
        }
    };
    let mut ws = match tungstenite::accept_hdr(stream, check) {
        Ok(ws) => ws,
        Err(_) => return,
    };
    let _ = ws.get_ref().set_read_timeout(Some(Duration::from_millis(30)));
    let (tx, rx) = mpsc::channel::<String>();
    if let Ok(mut list) = shared().clients.lock() {
        list.push(tx);
    }
    let hello = format!("{{\"t\":\"hi\",\"v\":\"{}\",\"bind\":{}}}", VERSION, shared().bind.load(Ordering::SeqCst));
    if ws.send(tungstenite::Message::Text(hello)).is_err() {
        return;
    }
    loop {
        match ws.read() {
            Ok(tungstenite::Message::Text(t)) => on_site_msg(&t),
            Ok(tungstenite::Message::Close(_)) => return,
            Ok(_) => {}
            Err(tungstenite::Error::Io(e)) if e.kind() == ErrorKind::WouldBlock || e.kind() == ErrorKind::TimedOut => {}
            Err(_) => return,
        }
        while let Ok(m) = rx.try_recv() {
            if ws.send(tungstenite::Message::Text(m)).is_err() {
                return;
            }
        }
    }
}

fn on_site_msg(t: &str) {
    let s = shared();
    if t.contains("\"t\":\"capture\"") {
        s.capture.store(true, Ordering::SeqCst);
    } else if t.contains("\"t\":\"bind\"") {
        if let Some(i) = t.find("\"vk\":") {
            let n: String = t[i + 5..].chars().take_while(|c| c.is_ascii_digit()).collect();
            if let Ok(vk) = n.parse::<u32>() {
                if vk > 0 && vk < 2000 {
                    s.bind.store(vk, Ordering::SeqCst);
                    save_bind(vk);
                }
            }
        }
    }
}

// ---------------- abrir a janela da voz ----------------

/// sdyvoz://join?t=TOKEN -> https://sdy-voz.shardweb.app/?t=TOKEN&app=1
fn url_from_arg(arg: Option<&str>) -> String {
    if let Some(a) = arg {
        if let Some(i) = a.find("t=") {
            let tok: String = a[i + 2..].chars().take_while(|c| c.is_ascii_alphanumeric()).take(40).collect();
            if tok.len() >= 16 {
                return format!("{}/?t={}&app=1", SITE, tok);
            }
        }
    }
    format!("{}/?app=1", SITE)
}

#[cfg(windows)]
fn find_browsers() -> Vec<PathBuf> {
    use std::os::windows::process::CommandExt;
    const NO_WINDOW: u32 = 0x0800_0000;
    let mut out: Vec<PathBuf> = Vec::new();
    let rels = ["Microsoft\\Edge\\Application\\msedge.exe", "Google\\Chrome\\Application\\chrome.exe", "BraveSoftware\\Brave-Browser\\Application\\brave.exe"];
    for rel in rels {
        for var in ["ProgramFiles(x86)", "ProgramFiles", "ProgramW6432", "LOCALAPPDATA"] {
            if let Some(p) = std::env::var_os(var) {
                let f = PathBuf::from(p).join(rel);
                if f.exists() && !out.contains(&f) {
                    out.push(f);
                }
            }
        }
    }
    // caminho registrado no Windows (App Paths)
    for exe in ["msedge.exe", "chrome.exe"] {
        for root in ["HKLM", "HKCU"] {
            let key = format!("{}\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Paths\\{}", root, exe);
            if let Ok(o) = std::process::Command::new("reg.exe").args(["query", &key, "/ve"]).creation_flags(NO_WINDOW).output() {
                let txt = String::from_utf8_lossy(&o.stdout);
                for line in txt.lines() {
                    if let Some(i) = line.find("REG_SZ") {
                        let v = line[i + 6..].trim().trim_matches('"');
                        let f = PathBuf::from(v);
                        if f.exists() && !out.contains(&f) {
                            out.push(f);
                        }
                    }
                }
            }
        }
    }
    out
}

#[cfg(windows)]
fn log(msg: &str) {
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(data_dir().join("log.txt")) {
        let _ = writeln!(f, "{}", msg);
    }
}

#[cfg(windows)]
fn open_window(url: &str) {
    use std::os::windows::process::CommandExt;
    const NO_WINDOW: u32 = 0x0800_0000;
    let profile = data_dir().join("janela");
    for b in find_browsers() {
        let r = std::process::Command::new(&b)
            .arg(format!("--app={}", url))
            .arg(format!("--user-data-dir={}", profile.display()))
            .arg("--no-first-run")
            .arg("--no-default-browser-check")
            .arg("--autoplay-policy=no-user-gesture-required")
            .arg("--disable-features=LocalNetworkAccessChecks,PrivateNetworkAccessRespectPreflightResults")
            .arg("--window-size=520,860")
            .creation_flags(NO_WINDOW)
            .spawn();
        match r {
            Ok(_) => { log(&format!("janela aberta com {}", b.display())); return; }
            Err(e) => log(&format!("falhou {}: {}", b.display(), e)),
        }
    }
    // sem Edge/Chrome: abre no navegador padrao
    log("nenhum Edge/Chrome encontrado, usando navegador padrao");
    let _ = std::process::Command::new("rundll32.exe")
        .args(["url.dll,FileProtocolHandler", url])
        .creation_flags(NO_WINDOW)
        .spawn();
}

#[cfg(not(windows))]
fn open_window(url: &str) {
    let _ = std::process::Command::new("xdg-open").arg(url).spawn();
}

/// Registra sdyvoz:// e o inicio junto com o Windows (so para o usuario atual).
#[cfg(windows)]
fn register() {
    use std::os::windows::process::CommandExt;
    const NO_WINDOW: u32 = 0x0800_0000;
    let exe = match std::env::current_exe() {
        Ok(p) => p.display().to_string(),
        Err(_) => return,
    };
    let reg = |args: &[&str]| {
        let _ = std::process::Command::new("reg.exe").args(args).creation_flags(NO_WINDOW).status();
    };
    reg(&["add", "HKCU\\Software\\Classes\\sdyvoz", "/ve", "/d", "URL:SDY Voz", "/f"]);
    reg(&["add", "HKCU\\Software\\Classes\\sdyvoz", "/v", "URL Protocol", "/d", "", "/f"]);
    let cmd = format!("\"{}\" \"%1\"", exe);
    reg(&["add", "HKCU\\Software\\Classes\\sdyvoz\\shell\\open\\command", "/ve", "/d", &cmd, "/f"]);
    let run = format!("\"{}\" --bg", exe);
    reg(&["add", "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run", "/v", "SDYVoz", "/d", &run, "/f"]);
}

#[cfg(not(windows))]
fn register() {}

// ---------------- hook global de teclado e mouse ----------------

#[cfg(windows)]
mod hook {
    use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    unsafe extern "system" fn kb(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code >= 0 {
            let k = &*(lparam as *const KBDLLHOOKSTRUCT);
            match wparam as u32 {
                WM_KEYDOWN | WM_SYSKEYDOWN => super::on_input(k.vkCode, true),
                WM_KEYUP | WM_SYSKEYUP => super::on_input(k.vkCode, false),
                _ => {}
            }
        }
        CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam)
    }

    unsafe extern "system" fn mouse(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code >= 0 {
            let m = &*(lparam as *const MSLLHOOKSTRUCT);
            let x = (m.mouseData >> 16) & 0xffff;
            let xb = if x == 1 { 1005 } else { 1006 };
            match wparam as u32 {
                WM_XBUTTONDOWN => super::on_input(xb, true),
                WM_XBUTTONUP => super::on_input(xb, false),
                WM_MBUTTONDOWN => super::on_input(1004, true),
                WM_MBUTTONUP => super::on_input(1004, false),
                _ => {}
            }
        }
        CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam)
    }

    pub fn run() {
        unsafe {
            let hmod = GetModuleHandleW(std::ptr::null());
            SetWindowsHookExW(WH_KEYBOARD_LL, Some(kb), hmod, 0);
            SetWindowsHookExW(WH_MOUSE_LL, Some(mouse), hmod, 0);
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}

#[cfg(not(windows))]
mod hook {
    pub fn run() {
        loop {
            std::thread::sleep(std::time::Duration::from_secs(3600));
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let background = args.iter().any(|a| a == "--bg");
    let link = args.iter().find(|a| a.starts_with("sdyvoz:")).map(|s| s.as_str());

    match TcpListener::bind(("127.0.0.1", PORT)) {
        Ok(listener) => {
            register();
            shared();
            std::thread::spawn(move || serve(listener));
            if !background {
                open_window(&url_from_arg(link));
            }
            hook::run();
        }
        Err(_) => {
            // ja tem um SDY Voz rodando: so abre a janela
            if !background {
                open_window(&url_from_arg(link));
            }
        }
    }
}
