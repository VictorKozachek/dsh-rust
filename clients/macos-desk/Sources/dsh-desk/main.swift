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
    struct Card {
        let id: String
        let title: String
        let column: String
        let role: String
    }

    private(set) var cards: [Card] = []
    private(set) var boardID: String?
    private(set) var boardName = ""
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

    /// Разобрать ответ `/v1/boards/{id}`: карточки и лимит.
    func applyBoard(_ json: String) {
        guard
            let data = json.data(using: .utf8),
            let root = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
        else { return }
        boardName = (root["board"] as? [String: Any])?["name"] as? String ?? ""
        let list = (root["cards"] as? [[String: Any]]) ?? []
        cards = list.map { item in
            Card(
                id: (item["id"] as? String) ?? "",
                title: (item["title"] as? String) ?? "?",
                column: (item["column"] as? String) ?? "backlog",
                role: (item["role"] as? String) ?? ""
            )
        }
        DispatchQueue.main.async { [weak self] in self?.onChange?() }
    }

    func applyBoards(_ json: String) {
        guard
            let data = json.data(using: .utf8),
            let root = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
            let boards = root["boards"] as? [[String: Any]],
            let first = boards.first
        else { return }
        boardID = first["id"] as? String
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
    private var cardsTable: NSTableView!
    private var boardTitle: NSTextField!
    private var actionStatus: NSTextField!
    private var cardRows: [DeskModel.Card] = []
    private var client: DshClient?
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
        content.autoresizingMask = [.width, .height]

        header = NSTextField(labelWithString: "подключение…")
        header.font = NSFont.monospacedSystemFont(ofSize: 12, weight: .medium)
        header.frame = NSRect(x: 16, y: frame.height - 40, width: frame.width - 32, height: 24)
        header.autoresizingMask = [.width, .minYMargin]
        content.addSubview(header)

        let leftWidth = (frame.width - 36) * 0.45
        let scroll = NSScrollView(frame: NSRect(x: 12, y: 52, width: leftWidth, height: frame.height - 100))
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

        // Правая колонка: доска выбранного проекта.
        boardTitle = NSTextField(labelWithString: "доска")
        boardTitle.font = NSFont.systemFont(ofSize: 11, weight: .semibold)
        boardTitle.frame = NSRect(x: leftWidth + 22, y: frame.height - 40, width: frame.width - leftWidth - 34, height: 18)
        boardTitle.autoresizingMask = [.width, .minYMargin]
        content.addSubview(boardTitle)

        let cardsScroll = NSScrollView(
            frame: NSRect(x: leftWidth + 20, y: 52, width: frame.width - leftWidth - 32, height: frame.height - 100)
        )
        cardsScroll.autoresizingMask = [.width, .height]
        cardsScroll.hasVerticalScroller = true
        cardsScroll.borderType = .bezelBorder
        cardsTable = NSTableView(frame: cardsScroll.bounds)
        cardsTable.headerView = nil
        cardsTable.rowHeight = 30
        cardsTable.dataSource = self
        cardsTable.delegate = self
        cardsTable.addTableColumn(NSTableColumn(identifier: NSUserInterfaceItemIdentifier("cards")))
        cardsScroll.documentView = cardsTable
        content.addSubview(cardsScroll)

        // Нижняя панель действий: они работают через то же ядро dsh-ffi.
        let bar = NSStackView(frame: NSRect(x: 12, y: 12, width: frame.width - 24, height: 28))
        bar.orientation = .horizontal
        bar.spacing = 8
        bar.autoresizingMask = [.width, .maxYMargin]
        for (title, selector) in [
            ("Взять работу", #selector(claimWork)),
            ("Дальше", #selector(moveNext)),
            ("Влить", #selector(moveMerged)),
            ("Назад", #selector(moveBack)),
        ] {
            let button = NSButton(title: title, target: self, action: selector)
            button.bezelStyle = .rounded
            button.font = NSFont.systemFont(ofSize: 11)
            bar.addArrangedSubview(button)
        }
        actionStatus = NSTextField(labelWithString: "")
        actionStatus.font = NSFont.systemFont(ofSize: 10.5)
        actionStatus.textColor = .secondaryLabelColor
        bar.addArrangedSubview(actionStatus)
        content.addSubview(bar)

        window.contentView = content
        window.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)

        model.onChange = { [weak self] in self?.refresh() }
        connect()
    }

    private func connect() {
        do {
            let client = try DshClient(baseUrl: baseURL, token: token)
            self.client = client
            _ = client.watchOverview(listener: DeskListener(model: model))
            model.fail("подключено к \(baseURL)")
            loadBoard()
        } catch {
            model.fail("ошибка клиента: \(error)")
        }
    }

    /// Доска и карточки: нужны для действий, не только для наблюдения.
    private func loadBoard() {
        guard let client else { return }
        Task { [weak self] in
            guard let self else { return }
            do {
                let boards = try await client.boards()
                self.model.applyBoards(boards)
                if let boardID = self.model.boardID {
                    let board = try await client.board(boardId: boardID)
                    self.model.applyBoard(board)
                }
            } catch {
                self.model.fail("доска недоступна: \(error)")
            }
        }
    }

    private func selectedCard() -> DeskModel.Card? {
        let row = cardsTable.selectedRow
        return row >= 0 && row < cardRows.count ? cardRows[row] : nil
    }

    private func perform(_ title: String, _ body: @escaping (DshClient) async throws -> String) {
        guard let client else { return }
        Task { [weak self] in
            guard let self else { return }
            do {
                let result = try await body(client)
                self.actionStatus.stringValue = "\(title): \(result.prefix(120))"
                self.loadBoard()
            } catch {
                self.actionStatus.stringValue = "\(title) — ошибка: \(error)"
            }
        }
    }

    @objc private func claimWork() {
        guard let boardID = model.boardID else { return }
        perform("взял работу") { client in
            try await client.claim(boardId: boardID, role: "worker", owner: "desk")
        }
    }

    @objc private func moveNext() {
        let next = ["backlog": "ready", "ready": "in-progress", "in-progress": "in-review",
                    "in-review": "testing", "testing": "ready-to-merge"]
        guard let card = selectedCard(), let to = next[card.column] else {
            actionStatus.stringValue = "выбери карточку в колонке, откуда есть ход дальше"
            return
        }
        perform("переместил в \(to)") { client in
            try await client.moveCard(cardId: card.id, to: to, actor: "desk")
        }
    }

    @objc private func moveMerged() {
        guard let card = selectedCard() else { return }
        perform("влил") { client in
            try await client.moveCard(cardId: card.id, to: "merged", actor: "desk")
        }
    }

    @objc private func moveBack() {
        guard let card = selectedCard() else { return }
        perform("вернул в очередь") { client in
            try await client.moveCard(cardId: card.id, to: "ready", actor: "desk")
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

        cardRows = model.cards
        boardTitle.stringValue = model.boardName.isEmpty ? "доска" : "доска: \(model.boardName)"
        cardsTable.reloadData()
    }

    func numberOfRows(in tableView: NSTableView) -> Int {
        tableView === cardsTable ? cardRows.count : rows.count
    }

    func tableView(_ tableView: NSTableView, viewFor tableColumn: NSTableColumn?, row: Int) -> NSView? {
        if tableView === cardsTable {
            let card = cardRows[row]
            let columnLabels = ["backlog": "бэклог", "ready": "очередь", "in-progress": "в работе",
                                "in-review": "ревью", "testing": "тесты",
                                "ready-to-merge": "к слиянию", "merged": "влито", "blocked": "блок"]
            let label = NSTextField(labelWithString: "[\(columnLabels[card.column] ?? card.column)] \(card.title)")
            label.font = NSFont.systemFont(ofSize: 11.5)
            label.textColor = card.column == "merged" ? .secondaryLabelColor : .labelColor
            return label
        }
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

// Проверка действий без окна: взять работу и переместить карточку через то же ядро.
if CommandLine.arguments.contains("--action-check") {
    Task {
        do {
            let client = try DshClient(baseUrl: base, token: token)
            let boards = try await client.boards()
            guard
                let data = boards.data(using: .utf8),
                let root = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
                let first = (root["boards"] as? [[String: Any]])?.first,
                let boardID = first["id"] as? String
            else {
                print("досок нет")
                exit(4)
            }
            let taken = try await client.claim(boardId: boardID, role: "worker", owner: "desk-check")
            let options: JSONSerialization.ReadingOptions = [.fragmentsAllowed]
            guard
                let takenData = taken.data(using: .utf8),
                let root = try JSONSerialization.jsonObject(with: takenData, options: options)
                    as? [String: Any],
                let card = root["card"] as? [String: Any],
                let cardID = card["id"] as? String
            else {
                print("свободной работы нет: \(taken.prefix(80))")
                exit(4)
            }
            print("взял карточку: \(card["title"] ?? "?") [\(card["column"] ?? "?")]")
            let moved = try await client.moveCard(cardId: cardID, to: "in-review", actor: "desk-check")
            guard
                let movedData = moved.data(using: .utf8),
                let movedRoot = try JSONSerialization.jsonObject(with: movedData) as? [String: Any]
            else {
                print("ответ перемещения не разобран")
                exit(5)
            }
            let updated = (movedRoot["card"] as? [String: Any]) ?? movedRoot
            print("переместил: колонка теперь \(updated["column"] ?? "?")")
            let board = try await client.board(boardId: boardID)
            if let boardData = board.data(using: .utf8),
               let listing = try JSONSerialization.jsonObject(with: boardData) as? [String: Any],
               let cards = listing["cards"] as? [[String: Any]] {
                let summary = cards.map { "\($0["column"] ?? "?"):\($0["title"] ?? "?")" }
                print("доска: " + summary.joined(separator: " | "))
            }
            exit(0)
        } catch {
            FileHandle.standardError.write(Data("ошибка: \(error)\n".utf8))
            exit(1)
        }
    }
    RunLoop.main.run()
    exit(0)
}

let app = NSApplication.shared
app.setActivationPolicy(.regular)
let delegate = DeskWindow(baseURL: base, token: token)
app.delegate = delegate
app.run()
