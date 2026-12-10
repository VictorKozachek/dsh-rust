// Kotlin UI на общем ядре: окно «кто работает» (Swing, без внешних зависимостей).
//
// Два режима:
//   java ... UiMainKt            — окно с потоком обзора;
//   java ... UiMainKt --render out.png — отрисовать кадр в PNG без экрана (проверка в headless-среде).
//
// Адрес и токен: DSH_ADDRESS / DSH_TOKEN.

import uniffi.dsh_ffi.DshClient
import uniffi.dsh_ffi.FfiException
import uniffi.dsh_ffi.OverviewListener
import uniffi.dsh_ffi.OverviewWatch
import java.awt.BorderLayout
import java.awt.Color
import java.awt.Component
import java.awt.Dimension
import java.awt.Font
import java.awt.Graphics2D
import java.awt.image.BufferedImage
import java.io.File
import javax.imageio.ImageIO
import javax.swing.BorderFactory
import javax.swing.BoxLayout
import javax.swing.JFrame
import javax.swing.JLabel
import javax.swing.JPanel
import javax.swing.JScrollPane
import javax.swing.SwingUtilities

/// Состояние экрана: строки и сводка из кадра обзора.
class LiveState {
    var summary: String = "нет связи"
    var rows: MutableList<Pair<String, String>> = mutableListOf() // (заголовок, состояние)
    var status: String = ""

    /// Разобрать кадр обзора в строки (через настоящий парсер, а не регулярки).
    fun apply(json: String) {
        val root = JsonParser.parse(json)
        val counters = root.objAt("counts")
        val total = root.objAt("sessions_total").num() ?: 0
        summary = "сессий $total · думают ${counters.objAt("thinking").num() ?: 0}" +
            " · инструменты ${counters.objAt("running").num() ?: 0}"

        val rows = mutableListOf<Pair<String, String>>()
        for (workspace in root.objAt("workspaces").arr()) {
            val name = workspace.objAt("name").str() ?: "?"
            val sessions = workspace.objAt("sessions").arr()
            if (sessions.isEmpty()) continue
            rows.add(name to "")
            for (session in sessions) {
                val sessionName = session.objAt("name").str() ?: session.objAt("id").str() ?: "?"
                rows.add("   $sessionName" to (session.objAt("activity").str() ?: "idle"))
            }
        }
        this.rows = rows
        status = "поток обновлений"
    }
}

/// Слушатель потока: обновляет состояние и перерисовывает окно.
class UiListener(private val state: LiveState, private val redraw: () -> Unit) : OverviewListener {
    override fun onOverview(snapshotJson: String) {
        state.apply(snapshotJson)
        redraw()
    }

    override fun onError(code: String, detail: String) {
        state.status = "поток прерван [$code]"
        redraw()
    }
}

/// Панель экрана: сводка сверху и список сессий.
fun buildPanel(state: LiveState): JPanel {
    val root = JPanel(BorderLayout())
    root.background = Color(0xF4F4F4)

    val header = JPanel(BorderLayout())
    header.background = Color(0xF4F4F4)
    header.border = BorderFactory.createEmptyBorder(16, 18, 8, 18)
    val title = JLabel("DSH — кто работает")
    title.font = Font("Helvetica", Font.BOLD, 22)
    header.add(title, BorderLayout.NORTH)
    val summary = JLabel(state.summary)
    summary.font = Font("Helvetica", Font.PLAIN, 12)
    summary.foreground = Color(0x66_6666)
    header.add(summary, BorderLayout.SOUTH)
    root.add(header, BorderLayout.NORTH)

    val list = JPanel()
    list.background = Color(0xF4F4F4)
    list.layout = BoxLayout(list, BoxLayout.Y_AXIS)
    list.border = BorderFactory.createEmptyBorder(4, 18, 12, 18)
    val colors = mapOf(
        "thinking" to Color(0x8B5CF6),
        "running" to Color(0x3B82F6),
        "editing" to Color(0xF59E0B),
        "idle" to Color(0x9CA3AF),
    )
    for ((label, activity) in state.rows) {
        val row = JPanel(BorderLayout())
        row.background = Color.WHITE
        row.border = BorderFactory.createCompoundBorder(
            BorderFactory.createMatteBorder(0, 0, 1, 0, Color(0xE5E7EB)),
            BorderFactory.createEmptyBorder(8, 12, 8, 12),
        )
        val name = JLabel(label)
        name.font = if (activity.isEmpty()) Font("Helvetica", Font.BOLD, 14) else Font("Helvetica", Font.PLAIN, 13)
        row.add(name, BorderLayout.WEST)
        if (activity.isNotEmpty()) {
            val stateLabel = JLabel(activity)
            stateLabel.font = Font("Helvetica", Font.PLAIN, 11)
            stateLabel.foreground = colors[activity] ?: Color(0x9CA3AF)
            row.add(stateLabel, BorderLayout.EAST)
        }
        row.maximumSize = Dimension(Int.MAX_VALUE, 36)
        list.add(row)
    }
    val scroll = JScrollPane(list)
    scroll.border = null
    root.add(scroll, BorderLayout.CENTER)

    val footer = JLabel(state.status)
    footer.font = Font("Helvetica", Font.PLAIN, 11)
    footer.foreground = Color(0x777777)
    footer.border = BorderFactory.createEmptyBorder(6, 18, 10, 18)
    root.add(footer, BorderLayout.SOUTH)
    return root
}

/// Отрисовать компонент в PNG (работает без экрана).
fun renderToPng(component: Component, file: File) {
    component.setSize(760, 480)
    component.doLayout()
    layoutTree(component)
    val image = BufferedImage(760, 480, BufferedImage.TYPE_INT_RGB)
    val graphics: Graphics2D = image.createGraphics()
    graphics.color = Color.WHITE
    graphics.fillRect(0, 0, 760, 480)
    component.paint(graphics)
    graphics.dispose()
    ImageIO.write(image, "png", file)
}

fun layoutTree(component: Component) {
    if (component is java.awt.Container) {
        component.doLayout()
        component.components.forEach { layoutTree(it) }
    }
}

fun main(args: Array<String>) {
    System.setProperty("java.awt.headless", if (args.contains("--render")) "true" else "false")
    val address = System.getenv("DSH_ADDRESS") ?: "http://127.0.0.1:7900"
    val token = System.getenv("DSH_TOKEN") ?: ""
    val state = LiveState()
    if (token.isEmpty()) {
        System.err.println("нужен DSH_TOKEN (bin/dsh-board.sh token)")
        kotlin.system.exitProcess(2)
    }

    var watch: OverviewWatch? = null
    var frame: JFrame? = null

    fun redraw() {
        SwingUtilities.invokeLater {
            frame?.contentPane?.let { content ->
                content.removeAll()
                content.add(buildPanel(state))
                content.revalidate()
                content.repaint()
            }
        }
    }

    try {
        val client = DshClient(address, token)
        if (args.contains("--render")) {
            // Один кадр: получить обзор, отрисовать в PNG, выйти.
            val json = kotlinx.coroutines.runBlocking { client.overview() }
            state.apply(json)
            val panel = buildPanel(state)
            val target = File(args.getOrNull(args.indexOf("--render") + 1) ?: "out.png")
            renderToPng(panel, target)
            println("кадр записан: ${target.absolutePath}")
            return
        }
        frame = JFrame("DSH — кто работает")
        frame.setDefaultCloseOperation(JFrame.EXIT_ON_CLOSE)
        frame.contentPane.add(buildPanel(state))
        frame.setSize(760, 480)
        frame.isVisible = true
        watch = client.watchOverview(UiListener(state) { redraw() })
    } catch (error: FfiException) {
        System.err.println("ошибка клиента: ${error.message}")
        kotlin.system.exitProcess(1)
    }
}
