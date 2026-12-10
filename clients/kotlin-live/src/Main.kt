// Kotlin-клиент DSH на общем ядре (uniffi): печатает поток обзора.
//
// Проверяет то, что нельзя проверить глазами в README: сгенерированные Kotlin-биндинги
// действительно вызывают нативное ядро и получают данные.
//
// Запуск: java -cp app.jar:jna.jar MainKt  (адрес и токен — DSH_ADDRESS / DSH_TOKEN)

import uniffi.dsh_ffi.DshClient
import uniffi.dsh_ffi.OverviewListener
import uniffi.dsh_ffi.OverviewWatch
import uniffi.dsh_ffi.FfiException
import kotlinx.coroutines.runBlocking
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/// Слушатель потока: печатает кадры обзора.
class Printer(private val done: CountDownLatch) : OverviewListener {
    override fun onOverview(snapshotJson: String) {
        val total = Regex("\"sessions_total\":(\\d+)").find(snapshotJson)?.groupValues?.get(1) ?: "?"
        val names = Regex("\"name\":\"([^\"]+)\"").findAll(snapshotJson).map { it.groupValues[1] }.take(4).toList()
        println("кадр: сессий $total, имена: ${names.joinToString(", ")}")
        done.countDown()
    }

    override fun onError(code: String, detail: String) {
        System.err.println("поток прерван [$code]: $detail")
        done.countDown()
    }
}

fun main() {
    val address = System.getenv("DSH_ADDRESS") ?: "http://127.0.0.1:7900"
    val token = System.getenv("DSH_TOKEN") ?: ""
    if (token.isEmpty()) {
        System.err.println("нужен DSH_TOKEN (bin/dsh-board.sh token)")
        kotlin.system.exitProcess(2)
    }
    val done = CountDownLatch(1)
    val watch: OverviewWatch
    try {
        val client = DshClient(address, token)
        // Асинхронный вызов через suspend-биндинг: проверяет и путь корутин, а не только поток.
        val overview = runBlocking { client.overview() }
        val total = Regex("\"sessions_total\":(\\d+)").find(overview)?.groupValues?.get(1) ?: "?"
        println("overview(): сессий $total")
        watch = client.watchOverview(Printer(done))
        println("подключено к $address")
    } catch (error: FfiException) {
        System.err.println("ошибка клиента: ${error.message}")
        kotlin.system.exitProcess(1)
        return
    }
    if (!done.await(15, TimeUnit.SECONDS)) {
        System.err.println("кадр не пришёл за 15 секунд")
        watch.stop()
        kotlin.system.exitProcess(3)
    }
    watch.stop()
    println("остановлено")
}
