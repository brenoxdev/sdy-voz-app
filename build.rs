// Coloca no .exe o icone, o nome do programa, a versao e o manifesto do Windows.
// Programa sem essas informacoes parece mais suspeito para o antivirus.
fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let versao = format!("{}.0", env!("CARGO_PKG_VERSION"));
    let manifesto = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity type="win32" name="Brenox.SDYVoz" version="{versao}"/>
  <description>SDY Voz</description>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}}"/>
    </application>
  </compatibility>
</assembly>
"#
    );
    let mut r = winresource::WindowsResource::new();
    r.set_icon("icon.ico")
        .set("ProductName", "SDY Voz")
        .set("FileDescription", "SDY Voz - voz por proximidade do Tropa do SDY")
        .set("CompanyName", "Brenox")
        .set("LegalCopyright", "Brenox")
        .set("OriginalFilename", "SDYVoz.exe")
        .set("InternalName", "SDYVoz")
        .set_manifest(&manifesto);
    r.compile().expect("nao consegui gravar os recursos do Windows no exe");
}
