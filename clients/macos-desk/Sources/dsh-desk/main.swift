// Десктопный клиент DSH: окно «кто работает» на общем ядре (uniffi).
//
// Токен — из переменной окружения DSH_TOKEN или из аргумента --token.
// Адрес — аргумент --url (по умолчанию http://127.0.0.1:7900).

import AppKit
import Foundation

// MARK: - Модель окна

/// Состояние окна: кадр обзора, разобранный в строки.
final class DeskModel {
    struct Session {
        let name: String
        let role: String
        let activity: String
    }

    struct Workspace {
        let name: String
        var sessions: [Session]
    }

    private(set) var counters: [String: Int] = [:]
    private(set) var total = 0
    private(set) var workspaces: [Workspace] = []
    private(set) var status = "подключение…"
    var onChange: (() -> Void)?

    func apply(_ json: String) {
        guard
            let data = json.data(using: .utf8),
            let root = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
        else { return }
        total = root["sessions_total"] as? Int ?? 0
        counters = (root["counts"] as? [String: Int]) ?? [:]
        var parsed: [Workspace] = []
        for group in (root["workspaces"] as? [[String: Any]]) ?? [] {
            let sessions = ((group["sessions"] as? [[String: Any]]) ?? []).map { item in
                Session(
                    name: (item["name"] as? String) ?? (item["id"] as? String) ?? "?",
                    role: (item["role"] as? String) ?? "",
                    activity: (item["activity"] as? String) ?? "idle"
                )
            }
            parsed.append(
                Workspace(name: (group["name"] as? String) ?? "?", sessions: sessions)
            )
        }
        workspaces = parsed.sorted { $0.name < $1.name }
        status = "поток обновлений"
        DispatchQueue.main.async { [weak self] in self?.onChange?() }
    }

    func fail(_ text: String) {
        status = text
        DispatchQueue.main.async { [weak self] in self?.onChange?() }
    }
}

/// Слушатель SSE-потока: обновляет модель.
final class DeskListener: OverviewListener {
    private let model: DeskModel

    init(model: DeskModel) {
        self.model = model
    }

    func onOverview(snapshotJson: String) {
        model.apply(snapshotJson)
    }

    func onError(code: String, detail: String) {
        model.fail("поток прерван [\(code)]: \(detail)")
    }
}

// MARK: - Окно

final class DeskWindow: NSObject, NSApplicationDelegate, NSTableViewDataSource, NSTableViewDelegate {
    private var window: NSWindow!
    private var table: NSTableView!
    private var header: NSTextField!
    private var model = DeskModel()
    private var rows: [(String, DeskModel.Session?)] = []
    private let baseURL: String
    private let token: String

    init(baseURL: String, token: String) {
        self.baseURL = baseURL
        self.token = token
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        let frame = NSRect(x: 0, y: 0, width: 760, height: 520)
        window = NSWindow(
            contentRect: frame,
            styleMask: [.titled, .closable, .resizable, .miniaturizable],
            backing: .buffered,
            defer: false
        )
        window.title = "DSH — кто работает"
        window.center()

        let content = NSView(frame: frame)
        content.autoresizingMask = [.width, .height]

        header = NSTextField(labelWithString: "подключение…")
        header.font = NSFont.monospacedSystemFont(ofSize: 12, weight: .medium)
        header.frame = NSRect(x: 16, y: frame.height - 40, width: frame.width - 32, height: 24)
        header.autoresizingMask = [.width, .minYMargin]
        content.addSubview(header)

        let scroll = NSScrollView(frame: NSRect(x: 12, y: 12, width: frame.width - 24, height: frame.height - 60))
        scroll.autoresizingMask = [.width, .height]
        scroll.hasVerticalScroller = true
        scroll.borderType = .bezelBorder

        table = NSTableView(frame: scroll.bounds)
        table.headerView = nil
        table.rowHeight = 22
        table.dataSource = self
        table.delegate = self
        table.addTableColumn(NSTableColumn(identifier: NSUserInterfaceItemIdentifier("main")))
        table.backgroundColor = .textBackgroundColor
        scroll.documentView = table
        content.addSubview(scroll)

        window.contentView = content
        window.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)

        model.onChange = { [weak self] in self?.refresh() }
        connect()
    }

    private func connect() {
        do {
            let client = try DshClient(baseUrl: baseURL, token: token)
            _ = client.watchOverview(listener: DeskListener(model: model))
            model.fail("подключено к \(baseURL)")
        } catch {
            model.fail("ошибка клиента: \(error)")
        }
    }

    private func refresh() {
        var rows: [(String, DeskModel.Session?)] = []
        for workspace in model.workspaces {
            rows.append((workspace.name, nil))
            for session in workspace.sessions {
                rows.append(("   \(session.name)  ·  \(session.role)", session))
            }
        }
        self.rows = rows
        let counts = ["thinking": "думают", "running": "инструменты", "editing": "правят", "idle": "простой"]
            .map { "\($0.value) \(model.counters[$0.key] ?? 0)" }
            .joined(separator: " · ")
        header.stringValue = "сессий \(model.total) · \(counts)   —   \(model.status)"
        table.reloadData()
    }

    func numberOfRows(in tableView: NSTableView) -> Int {
        rows.count
    }

    func tableView(_ tableView: NSTableView, viewFor tableColumn: NSTableColumn?, row: Int) -> NSView? {
        let (text, session) = rows[row]
        let label = NSTextField(labelWithString: text)
        label.font = session == nil
            ? NSFont.systemFont(ofSize: 12, weight: .semibold)
            : NSFont.monospacedSystemFont(ofSize: 11.5, weight: .regular)
        if let session {
            let colors: [String: NSColor] = [
                "thinking": .systemPurple,
                "running": .systemBlue,
                "editing": .systemOrange,
                "idle": .secondaryLabelColor,
            ]
            label.textColor = colors[session.activity] ?? .labelColor
        }
        return label
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        true
    }
}

// MARK: - Запуск

func argument(_ name: String) -> String? {
    let args = CommandLine.arguments
    guard let index = args.firstIndex(of: name), index + 1 < args.count else { return nil }
    return args[index + 1]
}

let environment = ProcessInfo.processInfo.environment
let token = argument("--token") ?? environment["DSH_TOKEN"] ?? ""
let base = argument("--url") ?? "http://127.0.0.1:7900"
guard !token.isEmpty else {
    FileHandle.standardError.write(Data("нужен токен: --token или DSH_TOKEN\n".utf8))
    exit(2)
}

// Проверка без окна: подключиться, получить кадр, напечатать, выйти.
// Нужна для сред без дисплея (CI, удалённая машина) — окно здесь не создаётся.
nonisolated(unsafe) var holderClient: DshClient?
nonisolated(unsafe) var holderWatch: OverviewWatch?

if CommandLine.arguments.contains("--self-check") {
    let model = DeskModel()
    model.onChange = {
        var lines = ["кадр обзора: сессий \(model.total)"]
        for workspace in model.workspaces where !workspace.sessions.isEmpty {
            let chips = workspace.sessions.map { "\($0.name)[\($0.activity)]" }
            lines.append("  \(workspace.name): " + chips.joined(separator: " "))
        }
        print(lines.joined(separator: "\n"))
        exit(0)
    }
    do {
        // Клиент и подписка обязаны жить до конца проверки: иначе поток закрывается вместе с ними.
        holderClient = try DshClient(baseUrl: base, token: token)
        holderWatch = holderClient?.watchOverview(listener: DeskListener(model: model))
    } catch {
        FileHandle.standardError.write(Data("ошибка клиента: \(error)\n".utf8))
        exit(1)
    }
    // Ждём кадр не дольше 10 секунд.
    DispatchQueue.main.asyncAfter(deadline: .now() + 10) {
        FileHandle.standardError.write(Data("кадр не пришёл за 10 с\n".utf8))
        exit(3)
    }
    RunLoop.main.run()
    exit(0)
}

let app = NSApplication.shared
app.setActivationPolicy(.regular)
let delegate = DeskWindow(baseURL: base, token: token)
app.delegate = delegate
app.run()
