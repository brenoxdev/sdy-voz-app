package app.sdyvoz.android

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle
import android.webkit.WebView
import androidx.core.app.ActivityCompat
import androidx.core.content.ContextCompat

// Tela principal: e a janela do Tauri (Rust) com o site da voz dentro.
// Aqui so ligamos a ponte com o site e tratamos o link sdyvoz://join?t=CODIGO.
class MainActivity : TauriActivity() {

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        SdyBridge.activity = this
        pedirPermissoes()
        lerLink(intent)
    }

    override fun onWebViewCreate(webView: WebView) {
        super.onWebViewCreate(webView)
        SdyBridge.anexar(webView, this)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        lerLink(intent)
    }

    private fun lerLink(i: Intent?) {
        val d = i?.data ?: return
        if (d.scheme == "sdyvoz") {
            val t = d.getQueryParameter("t")
            if (!t.isNullOrBlank()) SdyBridge.abrirLink(t)
        }
    }

    private fun pedirPermissoes() {
        val falta = mutableListOf<String>()
        if (ContextCompat.checkSelfPermission(this, Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED)
            falta.add(Manifest.permission.RECORD_AUDIO)
        if (Build.VERSION.SDK_INT >= 33 &&
            ContextCompat.checkSelfPermission(this, Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED)
            falta.add(Manifest.permission.POST_NOTIFICATIONS)
        if (falta.isNotEmpty()) ActivityCompat.requestPermissions(this, falta.toTypedArray(), 7101)
    }

    // A voz tem que continuar com o app em segundo plano: desfaz qualquer pausa da WebView.
    override fun onPause() {
        super.onPause()
        SdyBridge.manterVivo()
    }

    override fun onStop() {
        super.onStop()
        SdyBridge.manterVivo()
    }

    override fun onResume() {
        super.onResume()
        VozService.atualizar(this)
    }

    // Voltar com a voz ligada so manda o app pro fundo (fechar derrubaria a voz).
    @Deprecated("Deprecated in Java")
    override fun onBackPressed() {
        if (SdyBridge.conectado) moveTaskToBack(true) else super.onBackPressed()
    }

    override fun onDestroy() {
        if (isFinishing) VozService.parar(this)
        SdyBridge.soltar(this)
        super.onDestroy()
    }
}
