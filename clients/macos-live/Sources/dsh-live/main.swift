// Нативный клиент DSH: поток обзора через общее ядро (uniffi).
//
// Запуск: dsh-live <base-url>
// Токен — из переменной окружения DSH_TOKEN.

import Foundation

/// Печать кадра обзора в терминале.
func render(_ json: String) {
    guard
        let data = json.data(using: .utf8),
        let root = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
    else {
        print("не разобрал кадр обзора")
        return
    }
    let counts = root["counts"] as? [String: Any] ?? [:]
    let working = counts["working"] as? Int ?? 0
    let thinking = counts["thinking"] as? Int ?? 0
    let running = counts["running"] as? Int ?? 0
    let idle = counts["idle"] as? Int ?? 0
    let total = root["sessions_total"] as? Int ?? 0
    print("─ сессий \(total) · работают \(working) · думают \(thinking) · инструменты \(running) · простой \(idle)")

    let workspaces = root["workspaces"] as? [[String: Any]] ?? []
    for workspace in workspaces {
        let sessions = workspace["sessions"] as? [[String: Any]] ?? []
        guard !sessions.isEmpty else { continue }
        let name = workspace["name"] as? String ?? "?"
        let chips = sessions.map { session -> String in
            let title = (session["name"] as? String) ?? (session["id"] as? String) ?? "?"
            let activity = (session["activity"] as? String) ?? "idle"
            return "\(title)[\(activity)]"
        }
        print("  \(name): " + chips.joined(separator: " "))
    }
}

/// Слушатель потока: печатает кадры, ошибки — в stderr.
final class Printer: OverviewListener {
    func onOverview(snapshotJson: String) {
        render(snapshotJson)
    }

    func onError(code: String, detail: String) {
        FileHandle.standardError.write(Data("поток прерван [\(code)]: \(detail)\n".utf8))
    }
}

let arguments = CommandLine.arguments
guard arguments.count > 1 else {
    print("использование: dsh-live <base-url>  (токен в DSH_TOKEN)")
    exit(2)
}
let base = arguments[1]
let token = ProcessInfo.processInfo.environment["DSH_TOKEN"] ?? ""
guard !token.isEmpty else {
    print("нужен DSH_TOKEN (bin/dsh-board.sh token)")
    exit(2)
}

do {
    let client = try DshClient(baseUrl: base, token: token)
    let watch = client.watchOverview(listener: Printer())
    print("подключено к \(base), ждём кадры (Ctrl+C — выход)")
    // Держим поток, пока процесс живёт.
    let signal = DispatchSemaphore(value: 0)
    signalSignal(SIGINT, signal)
    while true {
        signal.wait()
        watch.stop()
        print("остановлено")
        exit(0)
    }
} catch {
    print("ошибка клиента: \(error)")
    exit(1)
}
