//! SDY Voz para Android.
//!
//! A casca do app e Rust (Tauri 2 / wry): abre o site da voz (https://sdy-voz.shardweb.app)
//! numa WebView, que faz todo o audio (WebRTC, audio 3D, radio, salas).
//! O que so existe na API do Android (servico em primeiro plano, notificacao fixa,
//! bolha flutuante por cima do jogo) fica nos arquivos Kotlin em `android-overrides/kotlin`,
//! que conversam com o site pela ponte `window.SDYAndroid` / `window.SDYNative`.

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .run(tauri::generate_context!())
        .expect("erro ao iniciar o SDY Voz");
}
