// So existe para compilar no PC durante testes. No celular quem roda e o lib.rs.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    sdy_voz_android_lib::run()
}
