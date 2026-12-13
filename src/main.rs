//! SDY Voz para PC (Windows)
//!
//! Janela propria e leve (WebView2 do Windows, o mesmo motor que ja vem no sistema),
//! sem abrir navegador. A voz continua rodando com a janela minimizada.
//!
//! - Observa a tecla do radio (Raw Input, sem hook global) em qualquer janela (inclusive com o Minecraft na frente)
//!   e avisa a pagina da voz por um WebSocket local (127.0.0.1:47823).
//! - So o site oficial (https://sdy-voz.shardweb.app) pode conectar, e ele so recebe
//!   a tecla escolhida para o radio. Nenhuma outra tecla sai do programa.
//! - Registra o link sdyvoz:// para o /voz do jogo abrir direto aqui.
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::io::ErrorKind;
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::window::{Icon, WindowBuilder};
use wry::{PermissionKind, PermissionResponse, WebContext, WebViewBuilder};

const PORT: u16 = 47823;
const SITE: &str = "https://sdy-voz.shardweb.app";
const VERSION: &str = env!("CARGO_PKG_VERSION");
const DEFAULT_BIND: u32 = 0x56; // V

enum UserEvent {
    Open(String),
}

struct Shared {
    bind: AtomicU32,
    capture: AtomicBool,
    down: AtomicBool,
    clients: Mutex<Vec<mpsc::Sender<String>>>,
    proxy: Mutex<Option<EventLoopProxy<UserEvent>>>,
}

static SHARED: OnceLock<Shared> = OnceLock::new();
fn shared() -> &'static Shared {
    SHARED.get_or_init(|| Shared {
        bind: AtomicU32::new(load_bind()),
        capture: AtomicBool::new(false),
        down: AtomicBool::new(false),
        clients: Mutex::new(Vec::new()),
        proxy: Mutex::new(None),
    })
}

fn data_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .or_else(|| std::env::var_os("APPDATA"))
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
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

/// Chamado para cada tecla/botao. Nunca bloqueia a tecla para o jogo.
#[allow(dead_code)]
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

// ---------------- servidor local para a pagina ----------------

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

fn json_str(t: &str, key: &str) -> Option<String> {
    let k = format!("\"{}\":\"", key);
    let i = t.find(&k)? + k.len();
    let end = t[i..].find('"')?;
    Some(t[i..i + end].to_string())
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
    } else if t.contains("\"t\":\"open\"") {
        // outra copia do app (aberta pelo link do jogo) pedindo pra trocar a pagina
        if let Some(arg) = json_str(t, "arg") {
            let url = url_from_arg(Some(&arg));
            if let Ok(p) = s.proxy.lock() {
                if let Some(p) = p.as_ref() {
                    let _ = p.send_event(UserEvent::Open(url));
                }
            }
        }
    }
}

/// Ja tem um SDY Voz aberto: manda o link pra ele e sai.
fn hand_off(arg: Option<&str>) {
    let Ok(stream) = TcpStream::connect(("127.0.0.1", PORT)) else { return };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    let req = tungstenite::client::IntoClientRequest::into_client_request(format!("ws://127.0.0.1:{}/", PORT));
    let Ok(mut req) = req else { return };
    if let Ok(v) = tungstenite::http::HeaderValue::from_str(SITE) {
        req.headers_mut().insert("origin", v);
    }
    if let Ok((mut ws, _)) = tungstenite::client(req, stream) {
        let a: String = arg.unwrap_or("").chars().filter(|c| c.is_ascii_alphanumeric() || ":/?=&".contains(*c)).take(120).collect();
        let _ = ws.send(tungstenite::Message::Text(format!("{{\"t\":\"open\",\"arg\":\"{}\"}}", a)));
        let _ = ws.close(None);
        std::thread::sleep(Duration::from_millis(200));
    }
}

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

// ---------------- Windows: registro, links e avisos ----------------

#[cfg(windows)]
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Registra o link sdyvoz:// so para o usuario atual (HKCU), pela API do Windows.
#[cfg(windows)]
fn register() {
    use windows_sys::Win32::System::Registry::{RegDeleteKeyValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ};
    let exe = match std::env::current_exe() {
        Ok(p) => p.display().to_string(),
        Err(_) => return,
    };
    let set = |key: &str, name: Option<&str>, val: &str| {
        let k = wide(key);
        let n = name.map(wide);
        let v = wide(val);
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                k.as_ptr(),
                n.as_ref().map_or(std::ptr::null(), |n| n.as_ptr()),
                REG_SZ,
                v.as_ptr() as *const _,
                (v.len() * 2) as u32,
            );
        }
    };
    set("Software\\Classes\\sdyvoz", None, "URL:SDY Voz");
    set("Software\\Classes\\sdyvoz", Some("URL Protocol"), "");
    set("Software\\Classes\\sdyvoz\\shell\\open\\command", None, &format!("\"{}\" \"%1\"", exe));
    // versoes antigas abriam junto com o Windows: remove isso
    let (k, n) = (wide("Software\\Microsoft\\Windows\\CurrentVersion\\Run"), wide("SDYVoz"));
    unsafe {
        RegDeleteKeyValueW(HKEY_CURRENT_USER, k.as_ptr(), n.as_ptr());
    }
}

#[cfg(not(windows))]
fn register() {}

/// Abre links de fora (Discord etc.) no navegador padrao.
#[cfg(windows)]
fn open_external(url: &str) {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return;
    }
    let (op, u) = (wide("open"), wide(url));
    unsafe {
        ShellExecuteW(std::ptr::null_mut(), op.as_ptr(), u.as_ptr(), std::ptr::null(), std::ptr::null(), 1);
    }
}

#[cfg(not(windows))]
fn open_external(_url: &str) {}

#[cfg(windows)]
fn alert(msg: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONWARNING, MB_OK};
    let (m, t) = (wide(msg), wide("SDY Voz"));
    unsafe {
        MessageBoxW(std::ptr::null_mut(), m.as_ptr(), t.as_ptr(), MB_OK | MB_ICONWARNING);
    }
}

#[cfg(not(windows))]
fn alert(msg: &str) {
    eprintln!("{msg}");
}

// ---------------- tecla do radio (Raw Input) ----------------
//
// Usa o Raw Input do Windows (o mesmo que jogos usam para ler teclado e mouse),
// numa janela invisivel so de mensagens. Nao instala hook global, so observa,
// nunca bloqueia nem altera tecla nenhuma.

#[cfg(windows)]
mod hook {
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Input::{
        GetRawInputData, RegisterRawInputDevices, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER, RIDEV_INPUTSINK, RID_INPUT,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    const RI_KEY_BREAK: u16 = 1;
    const RI_KEY_E0: u16 = 2;

    fn key(vk: u16, make: u16, flags: u16) {
        let down = flags & RI_KEY_BREAK == 0;
        let e0 = flags & RI_KEY_E0 != 0;
        // o Raw Input manda Shift/Ctrl/Alt genericos; o app sempre usou esquerdo/direito
        let especifica = match vk {
            0x10 => if make == 0x36 { 0xA1 } else { 0xA0 },
            0x11 => if e0 { 0xA3 } else { 0xA2 },
            0x12 => if e0 { 0xA5 } else { 0xA4 },
            v => v,
        } as u32;
        super::on_input(especifica, down);
        if especifica != vk as u32 {
            super::on_input(vk as u32, down);
        }
    }

    fn mouse(botoes: u16) {
        for (bit, vk, down) in [
            (0x0010u16, 1004u32, true),
            (0x0020, 1004, false),
            (0x0040, 1005, true),
            (0x0080, 1005, false),
            (0x0100, 1006, true),
            (0x0200, 1006, false),
        ] {
            if botoes & bit != 0 {
                super::on_input(vk, down);
            }
        }
    }

    unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if msg == WM_INPUT {
            let mut ri: RAWINPUT = std::mem::zeroed();
            let mut size = std::mem::size_of::<RAWINPUT>() as u32;
            let n = GetRawInputData(
                lparam as _,
                RID_INPUT,
                &mut ri as *mut RAWINPUT as *mut _,
                &mut size,
                std::mem::size_of::<RAWINPUTHEADER>() as u32,
            );
            if n != u32::MAX && n > 0 {
                match ri.header.dwType {
                    1 => {
                        let k = ri.data.keyboard;
                        if k.VKey != 0 && k.VKey != 0xFF {
                            key(k.VKey, k.MakeCode, k.Flags);
                        }
                    }
                    0 => mouse((ri.data.mouse.Anonymous.ulButtons & 0xFFFF) as u16),
                    _ => {}
                }
            }
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }

    /// Janela invisivel em outro thread, so para receber o teclado e o mouse.
    pub fn install() {
        std::thread::spawn(|| unsafe {
            let hmod = GetModuleHandleW(std::ptr::null());
            let nome: Vec<u16> = "SDYVozTecla\0".encode_utf16().collect();
            let mut wc: WNDCLASSW = std::mem::zeroed();
            wc.lpfnWndProc = Some(proc_);
            wc.hInstance = hmod;
            wc.lpszClassName = nome.as_ptr();
            RegisterClassW(&wc);
            let hwnd = CreateWindowExW(
                0,
                nome.as_ptr(),
                nome.as_ptr(),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                std::ptr::null_mut(),
                hmod,
                std::ptr::null(),
            );
            if hwnd.is_null() {
                return;
            }
            let devs = [
                RAWINPUTDEVICE { usUsagePage: 1, usUsage: 6, dwFlags: RIDEV_INPUTSINK, hwndTarget: hwnd },
                RAWINPUTDEVICE { usUsagePage: 1, usUsage: 2, dwFlags: RIDEV_INPUTSINK, hwndTarget: hwnd },
            ];
            RegisterRawInputDevices(devs.as_ptr(), 2, std::mem::size_of::<RAWINPUTDEVICE>() as u32);
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        });
    }
}

#[cfg(not(windows))]
mod hook {
    pub fn install() {}
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let link = args.iter().find(|a| a.starts_with("sdyvoz:")).map(|s| s.as_str());

    let listener = match TcpListener::bind(("127.0.0.1", PORT)) {
        Ok(l) => l,
        Err(_) => {
            // ja esta aberto: passa o link pra janela que existe
            hand_off(link);
            return;
        }
    };
    register();

    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    *shared().proxy.lock().unwrap() = Some(event_loop.create_proxy());
    std::thread::spawn(move || serve(listener));

    let icon = Icon::from_rgba(include_bytes!("icon.rgba").to_vec(), 64, 64).ok();
    let window = match WindowBuilder::new()
        .with_title("SDY Voz")
        .with_inner_size(LogicalSize::new(480.0, 820.0))
        .with_min_inner_size(LogicalSize::new(360.0, 480.0))
        .with_window_icon(icon)
        .build(&event_loop)
    {
        Ok(w) => w,
        Err(e) => {
            alert(&format!("Nao consegui abrir a janela: {e}"));
            return;
        }
    };

    let mut ctx = WebContext::new(Some(data_dir().join("webview")));
    let builder = WebViewBuilder::new_with_web_context(&mut ctx)
        .with_url(url_from_arg(link))
        .with_background_color((14, 14, 18, 255))
        .with_permission_handler(|kind| match kind {
            PermissionKind::Microphone => PermissionResponse::Allow,
            _ => PermissionResponse::Default,
        })
        .with_navigation_handler(|url| {
            if url.starts_with(SITE) || url.starts_with("about:") {
                true
            } else {
                open_external(&url);
                false
            }
        })
        .with_new_window_req_handler(|url, _features| {
            open_external(&url);
            wry::NewWindowResponse::Deny
        });
    #[cfg(windows)]
    let builder = {
        use wry::WebViewBuilderExtWindows;
        builder.with_additional_browser_args(
            "--autoplay-policy=no-user-gesture-required --disable-features=LocalNetworkAccessChecks,PrivateNetworkAccessRespectPreflightResults --disable-background-timer-throttling --disable-renderer-backgrounding",
        )
    };
    let webview = match builder.build(&window) {
        Ok(w) => w,
        Err(e) => {
            alert(&format!(
                "Nao consegui abrir a voz. Instale o \"Microsoft Edge WebView2 Runtime\" (gratis, site da Microsoft) e abra o SDY Voz de novo.\n\nDetalhe: {e}"
            ));
            return;
        }
    };

    hook::install();

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::UserEvent(UserEvent::Open(url)) => {
                let _ = webview.load_url(&url);
                window.set_minimized(false);
                window.set_focus();
            }
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => {
                *control_flow = ControlFlow::Exit;
            }
            _ => {}
        }
    });
}
