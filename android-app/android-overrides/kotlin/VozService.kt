package app.sdyvoz.android

import android.Manifest
import android.annotation.SuppressLint
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.content.pm.ServiceInfo
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.Path
import android.graphics.PixelFormat
import android.graphics.RectF
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.PowerManager
import android.provider.Settings
import android.text.InputFilter
import android.text.InputType
import android.view.Gravity
import android.view.MotionEvent
import android.view.View
import android.view.ViewConfiguration
import android.view.WindowManager
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputMethodManager
import android.widget.EditText
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.TextView
import androidx.core.app.NotificationCompat
import androidx.core.content.ContextCompat
import kotlin.math.abs
import kotlin.math.hypot

// Servico em primeiro plano: mantem a voz viva com o jogo na frente,
// mostra a notificacao fixa e a bolha flutuante com o menu rapido.
class VozService : Service() {

    companion object {
        private const val CANAL = "sdyvoz"
        private const val NOTIF_ID = 4711
        @Volatile private var instancia: VozService? = null

        fun iniciar(ctx: Context) {
            val i = Intent(ctx, VozService::class.java)
            try { ContextCompat.startForegroundService(ctx, i) } catch (_: Throwable) {}
        }

        fun parar(ctx: Context) {
            ctx.stopService(Intent(ctx, VozService::class.java))
        }

        fun atualizar(ctx: Context) {
            instancia?.atualizarTudo()
        }
    }

    private val main = Handler(Looper.getMainLooper())
    private lateinit var wm: WindowManager
    private var wake: PowerManager.WakeLock? = null

    private var bolha: FrameLayout? = null
    private var bolhaMic: MicView? = null
    private var bolhaSelo: TextView? = null
    private var bolhaParams: WindowManager.LayoutParams? = null
    private var menu: LinearLayout? = null
    private var menuParams: WindowManager.LayoutParams? = null
    private var pediuSobreposicao = false

    private fun dp(v: Int) = (v * resources.displayMetrics.density).toInt()
    private fun dpf(v: Float) = v * resources.displayMetrics.density

    // cores do SDY Voz
    private val cFundo = Color.parseColor("#0E0E10")
    private val cCartao = Color.parseColor("#18181B")
    private val cCartao2 = Color.parseColor("#232327")
    private val cBorda = Color.parseColor("#2E2E33")
    private val cTexto = Color.parseColor("#F4F4F5")
    private val cTexto2 = Color.parseColor("#A1A1AA")
    private val cVermelho = Color.parseColor("#E5383B")
    private val cVerde = Color.parseColor("#22C55E")
    private val cAzul = Color.parseColor("#3B82F6")

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        instancia = this
        wm = getSystemService(Context.WINDOW_SERVICE) as WindowManager
        criarCanal()
        entrarPrimeiroPlano()
        try {
            val pm = getSystemService(Context.POWER_SERVICE) as PowerManager
            wake = pm.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "sdyvoz:voz").apply { setReferenceCounted(false); acquire(6 * 60 * 60 * 1000L) }
        } catch (_: Throwable) {}
        atualizarTudo()
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (intent?.action) {
            "MUTE" -> SdyBridge.acao("mute")
            "SAIR" -> SdyBridge.acao("sair")
            "RADIO" -> if (podeSobrepor()) { mostrarBolha(); abrirMenu(true) } else abrirApp()
        }
        return START_NOT_STICKY
    }

    override fun onDestroy() {
        instancia = null
        fecharMenu()
        bolha?.let { try { wm.removeView(it) } catch (_: Throwable) {} }
        bolha = null
        try { wake?.release() } catch (_: Throwable) {}
        super.onDestroy()
    }

    // ---------- notificacao ----------
    private fun criarCanal() {
        if (Build.VERSION.SDK_INT >= 26) {
            val nm = getSystemService(NotificationManager::class.java)
            val ch = NotificationChannel(CANAL, "Voz ligada", NotificationManager.IMPORTANCE_LOW)
            ch.description = "Aparece enquanto você está na voz do SDY"
            ch.setShowBadge(false)
            nm.createNotificationChannel(ch)
        }
    }

    private fun temMicPermissao() = ContextCompat.checkSelfPermission(this, Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED

    private fun entrarPrimeiroPlano() {
        val n = montarNotificacao()
        try {
            if (Build.VERSION.SDK_INT >= 30) {
                var tipo = ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK
                if (temMicPermissao()) tipo = tipo or ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE
                startForeground(NOTIF_ID, n, tipo)
            } else {
                startForeground(NOTIF_ID, n)
            }
        } catch (_: Throwable) {
            try { startForeground(NOTIF_ID, n) } catch (_: Throwable) {}
        }
    }

    private fun pi(acao: String, code: Int): PendingIntent {
        val i = Intent(this, VozService::class.java).setAction(acao)
        return PendingIntent.getService(this, code, i, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
    }

    private fun abrirAppPi(): PendingIntent {
        val i = Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_REORDER_TO_FRONT)
        return PendingIntent.getActivity(this, 9, i, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
    }

    private fun textoEstado(): String {
        val s = StringBuilder()
        s.append(
            when {
                !SdyBridge.temMic -> "Só ouvindo"
                SdyBridge.mutadoStaff -> "Mutado pela staff"
                SdyBridge.mutado -> "Microfone mutado"
                else -> "Microfone ligado"
            }
        )
        if (SdyBridge.surdo) s.append(" · som desligado")
        SdyBridge.radio?.let { s.append(" · rádio ").append(it) }
        return s.toString()
    }

    private fun montarNotificacao(): Notification {
        val perto = SdyBridge.perto
        val titulo = if (SdyBridge.conectado) "Conectado · $perto por perto" else "SDY Voz"
        val b = NotificationCompat.Builder(this, CANAL)
            .setSmallIcon(android.R.drawable.ic_btn_speak_now)
            .setContentTitle(titulo)
            .setContentText(textoEstado())
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setSilent(true)
            .setCategory(NotificationCompat.CATEGORY_CALL)
            .setColor(cVermelho)
            .setContentIntent(abrirAppPi())
        if (SdyBridge.temMic) b.addAction(0, if (SdyBridge.mutado) "Desmutar" else "Mutar", pi("MUTE", 1))
        b.addAction(0, "Rádio", pi("RADIO", 2))
        b.addAction(0, "Sair", pi("SAIR", 3))
        return b.build()
    }

    fun atualizarTudo() {
        main.post {
            try {
                val nm = getSystemService(NotificationManager::class.java)
                nm.notify(NOTIF_ID, montarNotificacao())
            } catch (_: Throwable) {}
            if (podeSobrepor()) {
                mostrarBolha()
                pintarBolha()
                if (menu != null && !menuRadios) montarMenuPrincipal()
            } else if (!pediuSobreposicao) {
                pediuSobreposicao = true
                pedirSobreposicao()
            }
        }
    }

    // ---------- bolha ----------
    private fun podeSobrepor() = Settings.canDrawOverlays(this)

    private fun pedirSobreposicao() {
        val prefs = getSharedPreferences("sdyvoz", Context.MODE_PRIVATE)
        if (prefs.getBoolean("pediuSobreposicao", false)) return
        prefs.edit().putBoolean("pediuSobreposicao", true).apply()
        try {
            val i = Intent(Settings.ACTION_MANAGE_OVERLAY_PERMISSION, Uri.parse("package:$packageName"))
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            startActivity(i)
        } catch (_: Throwable) {}
    }

    private fun tipoJanela() = WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY

    @SuppressLint("ClickableViewAccessibility")
    private fun mostrarBolha() {
        if (bolha != null) return
        val tam = dp(60)
        val f = FrameLayout(this)
        val fundo = GradientDrawable().apply { shape = GradientDrawable.OVAL; setColor(cCartao); setStroke(dp(3), cBorda) }
        f.background = fundo
        f.elevation = dpf(8f)
        val mic = MicView(this)
        f.addView(mic, FrameLayout.LayoutParams(dp(30), dp(30), Gravity.CENTER))
        val selo = TextView(this).apply {
            text = "R"; setTextColor(cTexto); textSize = 10f; typeface = Typeface.DEFAULT_BOLD
            gravity = Gravity.CENTER
            background = GradientDrawable().apply { cornerRadius = dpf(8f); setColor(cAzul) }
            setPadding(dp(5), 0, dp(5), 0)
            visibility = View.GONE
        }
        f.addView(selo, FrameLayout.LayoutParams(FrameLayout.LayoutParams.WRAP_CONTENT, dp(16), Gravity.TOP or Gravity.END))

        val prefs = getSharedPreferences("sdyvoz", Context.MODE_PRIVATE)
        val p = WindowManager.LayoutParams(
            tam, tam, tipoJanela(),
            WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or WindowManager.LayoutParams.FLAG_LAYOUT_NO_LIMITS,
            PixelFormat.TRANSLUCENT
        )
        p.gravity = Gravity.TOP or Gravity.START
        val larg = resources.displayMetrics.widthPixels
        p.x = prefs.getInt("bolhaX", larg - tam - dp(8))
        p.y = prefs.getInt("bolhaY", resources.displayMetrics.heightPixels / 3)

        val slop = ViewConfiguration.get(this).scaledTouchSlop
        var downX = 0f; var downY = 0f; var startX = 0; var startY = 0
        var moveu = false; var segurou = false
        val segurar = Runnable { segurou = true; abrirMenu(false) }
        f.setOnTouchListener { _, e ->
            when (e.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    downX = e.rawX; downY = e.rawY; startX = p.x; startY = p.y
                    moveu = false; segurou = false
                    main.postDelayed(segurar, 450)
                }
                MotionEvent.ACTION_MOVE -> {
                    val dx = e.rawX - downX; val dy = e.rawY - downY
                    if (!moveu && hypot(dx, dy) > slop) { moveu = true; main.removeCallbacks(segurar); fecharMenu() }
                    if (moveu) {
                        p.x = (startX + dx).toInt(); p.y = (startY + dy).toInt()
                        try { wm.updateViewLayout(f, p) } catch (_: Throwable) {}
                    }
                }
                MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                    main.removeCallbacks(segurar)
                    if (moveu) {
                        // gruda na borda mais perto
                        p.x = if (p.x + tam / 2 < larg / 2) dp(4) else larg - tam - dp(4)
                        try { wm.updateViewLayout(f, p) } catch (_: Throwable) {}
                        prefs.edit().putInt("bolhaX", p.x).putInt("bolhaY", p.y).apply()
                    } else if (!segurou && e.actionMasked == MotionEvent.ACTION_UP) {
                        if (menu != null) fecharMenu()
                        else if (SdyBridge.temMic) SdyBridge.acao("mute")
                        else abrirMenu(false)
                    }
                }
            }
            true
        }
        try { wm.addView(f, p) } catch (_: Throwable) { return }
        bolha = f; bolhaMic = mic; bolhaSelo = selo; bolhaParams = p
        pintarBolha()
    }

    private fun pintarBolha() {
        val f = bolha ?: return
        val mutado = SdyBridge.mutado || SdyBridge.mutadoStaff || !SdyBridge.temMic
        val anel = when {
            mutado -> cVermelho
            SdyBridge.tx -> cAzul
            SdyBridge.falando -> cVerde
            else -> cBorda
        }
        (f.background as? GradientDrawable)?.setStroke(dp(if (anel == cBorda) 2 else 4), anel)
        bolhaMic?.mutado = mutado
        bolhaMic?.cor = when { mutado -> cVermelho; SdyBridge.falando -> cVerde; else -> cTexto }
        bolhaMic?.invalidate()
        bolhaSelo?.visibility = if (SdyBridge.radio != null) View.VISIBLE else View.GONE
    }

    // ---------- menu rapido ----------
    private var menuRadios = false

    private fun cartao(cor: Int, raio: Float) = GradientDrawable().apply { cornerRadius = dpf(raio); setColor(cor) }

    private fun texto(t: String, tam: Float, cor: Int, negrito: Boolean = false) = TextView(this).apply {
        text = t; textSize = tam; setTextColor(cor)
        if (negrito) typeface = Typeface.DEFAULT_BOLD
    }

    private fun bloco(emoji: String, rotulo: String, sub: String?, corRotulo: Int, aoTocar: () -> Unit): LinearLayout {
        val l = LinearLayout(this)
        l.orientation = LinearLayout.VERTICAL
        l.gravity = Gravity.CENTER
        l.background = cartao(cCartao2, 14f)
        l.setPadding(dp(6), dp(10), dp(6), dp(10))
        l.addView(texto(emoji, 18f, cTexto).apply { gravity = Gravity.CENTER })
        l.addView(texto(rotulo, 12f, corRotulo, true).apply { gravity = Gravity.CENTER })
        if (sub != null) l.addView(texto(sub, 10f, cTexto2).apply { gravity = Gravity.CENTER; maxLines = 1 })
        l.setOnClickListener { aoTocar() }
        return l
    }

    private fun linha(vararg filhos: View): LinearLayout {
        val l = LinearLayout(this)
        l.orientation = LinearLayout.HORIZONTAL
        filhos.forEachIndexed { i, v ->
            val lp = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f)
            if (i > 0) lp.leftMargin = dp(8)
            l.addView(v, lp)
        }
        return l
    }

    @SuppressLint("ClickableViewAccessibility")
    private fun abrirMenu(direto: Boolean) {
        if (menu == null) {
            val m = LinearLayout(this)
            m.orientation = LinearLayout.VERTICAL
            m.background = cartao(cCartao, 20f)
            m.elevation = dpf(12f)
            m.setPadding(dp(14), dp(14), dp(14), dp(14))
            m.setOnTouchListener { _, e ->
                if (e.actionMasked == MotionEvent.ACTION_OUTSIDE) { fecharMenu(); true } else false
            }
            val larg = dp(256)
            val p = WindowManager.LayoutParams(
                larg, WindowManager.LayoutParams.WRAP_CONTENT, tipoJanela(),
                WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or WindowManager.LayoutParams.FLAG_WATCH_OUTSIDE_TOUCH,
                PixelFormat.TRANSLUCENT
            )
            p.gravity = Gravity.TOP or Gravity.START
            val bp = bolhaParams
            val tela = resources.displayMetrics.widthPixels
            if (bp != null) {
                p.x = if (bp.x > tela / 2) bp.x - larg - dp(8) else bp.x + dp(68)
                p.y = maxOf(dp(24), bp.y - dp(80))
            } else { p.x = dp(16); p.y = dp(120) }
            menu = m; menuParams = p
            if (direto) montarMenuRadios() else montarMenuPrincipal()
            try { wm.addView(m, p) } catch (_: Throwable) { menu = null; menuParams = null }
        } else {
            if (direto) montarMenuRadios() else montarMenuPrincipal()
        }
    }

    private fun fecharMenu() {
        val m = menu ?: return
        SdyBridge.acao("ptt", false)
        try { wm.removeView(m) } catch (_: Throwable) {}
        menu = null; menuParams = null; menuRadios = false
    }

    private fun focavel(sim: Boolean) {
        val m = menu ?: return
        val p = menuParams ?: return
        p.flags = if (sim) WindowManager.LayoutParams.FLAG_WATCH_OUTSIDE_TOUCH
        else WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or WindowManager.LayoutParams.FLAG_WATCH_OUTSIDE_TOUCH
        try { wm.updateViewLayout(m, p) } catch (_: Throwable) {}
    }

    @SuppressLint("ClickableViewAccessibility")
    private fun montarMenuPrincipal() {
        val m = menu ?: return
        menuRadios = false
        focavel(false)
        m.removeAllViews()
        val mut = SdyBridge.mutado || SdyBridge.mutadoStaff
        val cab = when {
            !SdyBridge.conectado -> "Conectando..."
            !SdyBridge.temMic -> "${SdyBridge.perto} por perto · só ouvindo"
            mut -> "${SdyBridge.perto} por perto · microfone mutado"
            else -> "${SdyBridge.perto} por perto · microfone ligado"
        }
        m.addView(texto(cab, 12f, cTexto2))
        val esp = LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT).apply { topMargin = dp(10) }

        val bMute = bloco(if (mut) "🔇" else "🎙️", if (mut) "Desmutar" else "Mutar", null, if (mut) cVermelho else cTexto) { SdyBridge.acao("mute") }
        if (!SdyBridge.temMic || SdyBridge.mutadoStaff) bMute.alpha = 0.4f
        val bDeaf = bloco(if (SdyBridge.surdo) "🔈" else "🎧", if (SdyBridge.surdo) "Ligar som" else "Ensurdecer", null, cTexto) { SdyBridge.acao("deaf") }
        m.addView(linha(bMute, bDeaf), esp)

        val bRadio = bloco("📻", "Rádio", (SdyBridge.radio ?: "nenhum") + " ›", cAzul) { montarMenuRadios() }
        val bApp = bloco("↗", "Abrir app", null, cTexto) { fecharMenu(); abrirApp() }
        m.addView(linha(bRadio, bApp), LinearLayout.LayoutParams(esp))

        if (SdyBridge.radio != null && SdyBridge.temMic) {
            val ptt = texto("📻  Segurar pra falar no rádio", 13f, cTexto, true).apply {
                gravity = Gravity.CENTER
                background = cartao(if (SdyBridge.tx) Color.parseColor("#1D4ED8") else cAzul, 14f)
                setPadding(dp(8), dp(14), dp(8), dp(14))
            }
            ptt.setOnTouchListener { v, e ->
                when (e.actionMasked) {
                    MotionEvent.ACTION_DOWN -> { SdyBridge.acao("ptt", true); v.background = cartao(Color.parseColor("#1D4ED8"), 14f) }
                    MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> { SdyBridge.acao("ptt", false); v.background = cartao(cAzul, 14f) }
                }
                true
            }
            m.addView(ptt, LinearLayout.LayoutParams(esp))
        }

        val sair = texto("Sair da voz", 12f, cVermelho, true).apply { gravity = Gravity.CENTER; setPadding(0, dp(6), 0, dp(2)) }
        sair.setOnClickListener { fecharMenu(); SdyBridge.acao("sair") }
        m.addView(sair, LinearLayout.LayoutParams(esp))
        relayout()
    }

    private fun montarMenuRadios() {
        val m = menu ?: return
        menuRadios = true
        m.removeAllViews()
        m.addView(texto("Escolher rádio", 16f, cTexto, true))
        m.addView(texto("Quem está no mesmo rádio se escuta de qualquer distância.", 11f, cTexto2))
        val esp = { LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT).apply { topMargin = dp(8) } }

        fun opcao(nome: String?, rotulo: String) {
            val sel = SdyBridge.radio == nome
            val t = texto((if (sel) "● " else "○ ") + rotulo, 14f, if (sel) cTexto else cTexto2, sel).apply {
                setPadding(dp(14), dp(12), dp(14), dp(12))
                background = GradientDrawable().apply {
                    cornerRadius = dpf(12f)
                    setColor(if (sel) Color.parseColor("#1E2A44") else cCartao2)
                    if (sel) setStroke(dp(1), cAzul)
                }
            }
            t.setOnClickListener { SdyBridge.acao("radio", nome ?: ""); main.postDelayed({ montarMenuPrincipal() }, 300) }
            m.addView(t, esp())
        }
        opcao(null, "Sem rádio")
        val recentes = SdyBridge.radiosRecentes(this).toMutableList()
        SdyBridge.radio?.let { if (it !in recentes) recentes.add(0, it) }
        recentes.take(5).forEach { opcao(it, it) }

        val linhaNovo = LinearLayout(this).apply { orientation = LinearLayout.HORIZONTAL; gravity = Gravity.CENTER_VERTICAL }
        val campo = EditText(this).apply {
            hint = "Nome do rádio novo"; setHintTextColor(cTexto2); setTextColor(cTexto); textSize = 14f
            isSingleLine = true
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
            filters = arrayOf(InputFilter.LengthFilter(16), InputFilter { src, _, _, _, _, _ ->
                src.toString().lowercase().filter { it in 'a'..'z' || it in '0'..'9' || it == '_' || it == '-' }
            })
            background = GradientDrawable().apply { cornerRadius = dpf(12f); setColor(cCartao2); setStroke(dp(1), cBorda) }
            setPadding(dp(12), dp(10), dp(12), dp(10))
            imeOptions = EditorInfo.IME_ACTION_GO
        }
        val entrar = texto("Entrar", 14f, cTexto, true).apply {
            background = cartao(cVermelho, 12f); setPadding(dp(14), dp(11), dp(14), dp(11))
        }
        val confirmar = {
            val v = campo.text.toString().trim()
            if (v.isNotEmpty()) {
                SdyBridge.acao("radio", v)
                (getSystemService(Context.INPUT_METHOD_SERVICE) as InputMethodManager).hideSoftInputFromWindow(campo.windowToken, 0)
                main.postDelayed({ montarMenuPrincipal() }, 300)
            }
        }
        entrar.setOnClickListener { confirmar() }
        campo.setOnEditorActionListener { _, _, _ -> confirmar(); true }
        campo.setOnFocusChangeListener { _, tem -> if (tem) focavel(true) }
        campo.setOnClickListener { focavel(true) }
        linhaNovo.addView(campo, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
        linhaNovo.addView(entrar, LinearLayout.LayoutParams(LinearLayout.LayoutParams.WRAP_CONTENT, LinearLayout.LayoutParams.WRAP_CONTENT).apply { leftMargin = dp(8) })
        m.addView(linhaNovo, esp())

        val voltar = texto("‹ Voltar", 12f, cTexto2, true).apply { setPadding(0, dp(8), 0, 0) }
        voltar.setOnClickListener { montarMenuPrincipal() }
        m.addView(voltar, esp())
        relayout()
    }

    private fun relayout() {
        val m = menu ?: return
        val p = menuParams ?: return
        try { wm.updateViewLayout(m, p) } catch (_: Throwable) {}
    }

    private fun abrirApp() {
        try {
            startActivity(Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_REORDER_TO_FRONT))
        } catch (_: Throwable) {}
    }

    // icone do microfone desenhado na mao (mesmo desenho do icone "mic" do site)
    class MicView(ctx: Context) : View(ctx) {
        var mutado = false
        var cor = Color.WHITE
        private val p = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.STROKE; strokeCap = Paint.Cap.ROUND; strokeJoin = Paint.Join.ROUND
        }
        private val caminho = Path()
        override fun onDraw(c: Canvas) {
            super.onDraw(c)
            val s = minOf(width, height) / 24f
            p.color = cor
            p.strokeWidth = 2.2f * s
            c.save()
            c.translate((width - 24 * s) / 2, (height - 24 * s) / 2)
            c.drawRoundRect(RectF(9 * s, 2 * s, 15 * s, 15 * s), 3 * s, 3 * s, p)
            caminho.reset()
            caminho.moveTo(19 * s, 10 * s)
            caminho.lineTo(19 * s, 12 * s)
            caminho.arcTo(RectF(5 * s, 5 * s, 19 * s, 19 * s), 0f, 180f, false)
            caminho.lineTo(5 * s, 10 * s)
            c.drawPath(caminho, p)
            c.drawLine(12 * s, 19 * s, 12 * s, 22 * s, p)
            if (mutado) c.drawLine(3 * s, 3 * s, 21 * s, 21 * s, p)
            c.restore()
        }
    }
}
