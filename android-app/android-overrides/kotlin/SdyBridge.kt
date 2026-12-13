package app.sdyvoz.android

import android.content.Context
import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.webkit.JavascriptInterface
import android.webkit.WebView
import org.json.JSONObject

// Ponte entre o site da voz (dentro da WebView) e o Android.
//  site -> app : window.SDYAndroid.estado(json)   (o site manda o estado a cada 400 ms)
//  app -> site : window.SDYNative.acao(acao, arg)  (bolha e notificacao mandam acoes)
object SdyBridge {
    const val SITE = "https://sdy-voz.shardweb.app"

    var webView: WebView? = null
    var activity: MainActivity? = null
    private val main = Handler(Looper.getMainLooper())
    private var linkPendente: String? = null

    // estado vindo do site
    @Volatile var conectado = false
    @Volatile var nome: String? = null
    @Volatile var temMic = true
    @Volatile var mutado = false
    @Volatile var mutadoStaff = false
    @Volatile var surdo = false
    @Volatile var radio: String? = null
    @Volatile var tx = false
    @Volatile var falando = false
    @Volatile var perto = 0

    fun anexar(w: WebView, a: MainActivity) {
        webView = w
        activity = a
        w.settings.mediaPlaybackRequiresUserGesture = false
        w.addJavascriptInterface(Ponte(a.applicationContext), "SDYAndroid")
        val pend = linkPendente
        if (pend != null) {
            linkPendente = null
            w.post { w.loadUrl(pend) }
        } else {
            // a interface so aparece no site depois de carregar a pagina de novo
            w.post { if (w.url != null) w.reload() }
        }
    }

    fun soltar(a: MainActivity) {
        if (activity === a) { activity = null; webView = null }
    }

    fun abrirLink(token: String) {
        val url = "$SITE/?app=1&t=" + Uri.encode(token)
        val w = webView
        if (w != null) main.post { w.loadUrl(url) } else linkPendente = url
    }

    fun manterVivo() {
        val w = webView ?: return
        try { w.onResume(); w.resumeTimers() } catch (_: Throwable) {}
    }

    // acoes: "mute", "deaf", "radio" (arg = nome ou vazio pra sair), "ptt" (arg = true/false), "sair"
    fun acao(a: String, arg: Any? = null) {
        val argJs = when (arg) {
            null -> "null"
            is Boolean -> arg.toString()
            else -> JSONObject.quote(arg.toString())
        }
        val js = "window.SDYNative&&window.SDYNative.acao(" + JSONObject.quote(a) + "," + argJs + ")"
        main.post { webView?.evaluateJavascript(js, null) }
    }

    fun radiosRecentes(ctx: Context): List<String> {
        val s = ctx.getSharedPreferences("sdyvoz", Context.MODE_PRIVATE).getString("radios", "") ?: ""
        return s.split(',').filter { it.isNotBlank() }
    }

    private fun lembrarRadio(ctx: Context, r: String) {
        val lista = (listOf(r) + radiosRecentes(ctx).filter { it != r }).take(6)
        ctx.getSharedPreferences("sdyvoz", Context.MODE_PRIVATE).edit().putString("radios", lista.joinToString(",")).apply()
    }

    class Ponte(private val ctx: Context) {
        @JavascriptInterface
        fun estado(json: String) {
            val o = try { JSONObject(json) } catch (_: Throwable) { return }
            val on = o.optBoolean("on")
            val novoRadio = if (o.isNull("radio")) null else o.optString("radio")
            val mudou = on != conectado || o.optBoolean("muted") != mutado || o.optBoolean("deaf") != surdo ||
                novoRadio != radio || o.optBoolean("tx") != tx || o.optBoolean("falando") != falando ||
                o.optInt("perto") != perto || o.optBoolean("staff") != mutadoStaff
            nome = if (o.isNull("nome")) null else o.optString("nome")
            temMic = o.optBoolean("mic", true)
            mutado = o.optBoolean("muted")
            mutadoStaff = o.optBoolean("staff")
            surdo = o.optBoolean("deaf")
            radio = novoRadio
            tx = o.optBoolean("tx")
            falando = o.optBoolean("falando")
            perto = o.optInt("perto")
            if (novoRadio != null) lembrarRadio(ctx, novoRadio)
            val estava = conectado
            conectado = on
            Handler(Looper.getMainLooper()).post {
                if (on && !estava) VozService.iniciar(ctx)
                else if (!on && estava) VozService.parar(ctx)
                else if (mudou) VozService.atualizar(ctx)
            }
        }
    }
}
