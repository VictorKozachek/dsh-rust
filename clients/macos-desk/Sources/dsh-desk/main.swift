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
        let id: String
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
    private(set) var workspaceIDs: [String: String] = [:]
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
                    id: (item["id"] as? String) ?? "",
                    name: (item["name"] as? String) ?? (item["id"] as? String) ?? "?",
                    role: (item["role"] as? String) ?? "",
                    activity: (item["activity"] as? String) ?? "idle"
                )
            }
            parsed.append(
                Workspace(name: (group["name"] as? String) ?? "?", sessions: sessions)
            )
        }
        workspaceIDs = Dictionary(
            ((root["workspaces"] as? [[String: Any]]) ?? []).compactMap { group in
                guard let id = group["id"] as? String, let name = group["name"] as? String else {
                    return nil
                }
                return (name, id)
            },
            uniquingKeysWith: { first, _ in first }
        )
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
    private var rows: [(String, DeskModel.Session?, String)] = []
    private var chatWindows: [ChatWindow] = []
    private var goalWindows: [GoalsWindow] = []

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
            ("Чат", #selector(openChat)),
            ("Цели", #selector(openGoals)),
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

    @objc private func openChat() {
        guard let client else { return }
        let row = table.selectedRow
        guard row >= 0 && row < rows.count, let session = rows[row].1 else {
            actionStatus.stringValue = "выбери сессию слева"
            return
        }
        guard !session.id.isEmpty else {
            actionStatus.stringValue = "выбери сессию слева"
            return
        }
        let chat = ChatWindow(client: client, sessionID: session.id)
        chat.show()
        chatWindows.append(chat)
        actionStatus.stringValue = "открыт чат \(session.name)"
    }

    @objc private func openGoals() {
        guard let client else { return }
        let row = table.selectedRow
        var workspaceID = ""
        if row >= 0 && row < rows.count {
            for index in stride(from: row, through: 0, by: -1) {
                if rows[index].1 == nil && !rows[index].0.isEmpty {
                    workspaceID = model.workspaceIDs[rows[index].0] ?? ""
                    break
                }
            }
        }
        if workspaceID.isEmpty {
            workspaceID = model.workspaceIDs.values.first ?? ""
        }
        guard !workspaceID.isEmpty else {
            actionStatus.stringValue = "не нашёл воркспейс"
            return
        }
        let goals = GoalsWindow(client: client, workspaceID: workspaceID)
        goals.show()
        goalWindows.append(goals)
        actionStatus.stringValue = "открыты цели проекта"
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

    /// Состояние активности по-русски: технические имена — не для глаз.
    static func activityLabel(_ activity: String) -> String {
        switch activity {
        case "thinking": return "думает"
        case "running": return "инструменты"
        case "editing": return "правит"
        case "asking": return "спрашивает"
        case "done": return "готово"
        case "waiting": return "ждёт"
        default: return "простой"
        }
    }

    private func refresh() {
        var rows: [(String, DeskModel.Session?, String)] = []
        for workspace in model.workspaces {
            rows.append((workspace.name, nil, ""))
            for session in workspace.sessions {
                let role = session.role.isEmpty ? "" : " · \(session.role)"
                rows.append(
                    ("   \(session.name)\(role)  ·  \(DeskWindow.activityLabel(session.activity))", session, session.id)
                )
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
        let (text, session, _) = rows[row]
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

// MARK: - Окно чата сессии

/// Чат с сессией: история сообщений и отправка. Правила (busy, лимиты) — на сервере.
final class ChatWindow: NSObject, NSWindowDelegate {
    private let window: NSWindow
    private let transcript: NSTextView
    private let input: NSTextField
    private let status: NSTextField
    private let client: DshClient
    private let sessionID: String
    private var timer: Timer?

    init(client: DshClient, sessionID: String) {
        self.client = client
        self.sessionID = sessionID
        let frame = NSRect(x: 0, y: 0, width: 620, height: 480)
        window = NSWindow(
            contentRect: frame,
            styleMask: [.titled, .closable, .resizable],
            backing: .buffered,
            defer: false
        )
        window.title = "Чат · \(sessionID)"
        window.center()

        let content = NSView(frame: frame)
        let scroll = NSScrollView(frame: NSRect(x: 10, y: 52, width: frame.width - 20, height: frame.height - 62))
        scroll.autoresizingMask = [.width, .height]
        scroll.hasVerticalScroller = true
        scroll.borderType = .bezelBorder
        transcript = NSTextView(frame: scroll.bounds)
        transcript.isEditable = false
        transcript.font = NSFont.monospacedSystemFont(ofSize: 11.5, weight: .regular)
        transcript.autoresizingMask = [.width]
        scroll.documentView = transcript
        content.addSubview(scroll)

        input = NSTextField(frame: NSRect(x: 10, y: 26, width: frame.width - 120, height: 24))
        input.autoresizingMask = [.width]
        input.placeholderString = "сообщение сессии…"
        input.target = nil
        content.addSubview(input)

        let send = NSButton(title: "Отправить", target: nil, action: nil)
        send.bezelStyle = .rounded
        send.frame = NSRect(x: frame.width - 104, y: 24, width: 94, height: 26)
        send.autoresizingMask = [.minXMargin]
        content.addSubview(send)

        status = NSTextField(labelWithString: "")
        status.font = NSFont.systemFont(ofSize: 10.5)
        status.textColor = .secondaryLabelColor
        status.frame = NSRect(x: 10, y: 6, width: frame.width - 20, height: 16)
        status.autoresizingMask = [.width]
        content.addSubview(status)

        super.init()
        send.target = self
        send.action = #selector(sendMessage)
        input.target = self
        input.action = #selector(sendMessage)
        window.contentView = content
        window.delegate = self
        reload()
        timer = Timer.scheduledTimer(withTimeInterval: 2.0, repeats: true) { [weak self] _ in
            self?.reload()
        }
    }

    func show() {
        window.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
    }

    func windowWillClose(_ notification: Notification) {
        timer?.invalidate()
        timer = nil
    }

    func reload() {
        Task { [weak self] in
            guard let self else { return }
            do {
                let json = try await client.messages(sessionId: sessionID, afterSeq: 0)
                let text = ChatWindow.render(json)
                await MainActor.run {
                    self.transcript.string = text
                    let end = self.transcript.string.count
                    self.transcript.scrollRangeToVisible(NSRange(location: end, length: 0))
                    self.status.stringValue = "история загружена"
                }
            } catch {
                await MainActor.run { self.status.stringValue = "ошибка истории: \(error)" }
            }
        }
    }

    @objc func sendMessage() {
        let content = input.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !content.isEmpty else { return }
        input.stringValue = ""
        Task { [weak self] in
            guard let self else { return }
            do {
                let answer = try await client.sendToSession(sessionId: sessionID, content: content)
                await MainActor.run { self.status.stringValue = "отправлено: \(answer.prefix(100))" }
                try? await Task.sleep(nanoseconds: 800_000_000)
                self.reload()
            } catch {
                await MainActor.run { self.status.stringValue = "не отправлено: \(error)" }
            }
        }
    }

    /// Текст истории для экрана: роль и её реплики.
    static func render(_ json: String) -> String {
        guard
            let data = json.data(using: .utf8),
            let root = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
            let messages = root["messages"] as? [[String: Any]]
        else { return "(история недоступна)" }
        if messages.isEmpty { return "(сообщений нет)" }
        return messages.map { message in
            let role = (message["role"] as? String) ?? "?"
            let parts = (message["content"] as? [[String: Any]]) ?? []
            let texts = parts.compactMap { $0["text"] as? String }.filter { !$0.isEmpty }
            let tools = parts.compactMap { $0["name"] as? String }
            var line = "[\(role)] " + texts.joined(separator: " ")
            if !tools.isEmpty { line += "  {инструменты: \(tools.joined(separator: ", "))}" }
            return line
        }.joined(separator: "\n\n")
    }
}

// MARK: - Окно целей

/// Цели воркспейса: утверждение версии, «ПОЕХАЛИ», стоп-кран.
final class GoalsWindow: NSObject, NSWindowDelegate {
    private let window: NSWindow
    private let text: NSTextView
    private let status: NSTextField
    private let client: DshClient
    private let workspaceID: String
    private var goals: [[String: Any]] = []
    private var targetButtons: [(NSButton, Selector)] = []

    init(client: DshClient, workspaceID: String) {
        self.client = client
        self.workspaceID = workspaceID
        let frame = NSRect(x: 0, y: 0, width: 560, height: 420)
        window = NSWindow(
            contentRect: frame,
            styleMask: [.titled, .closable, .resizable],
            backing: .buffered,
            defer: false
        )
        window.title = "DSH — цели проекта"
        window.center()

        let content = NSView(frame: frame)
        let scroll = NSScrollView(frame: NSRect(x: 10, y: 46, width: frame.width - 20, height: frame.height - 56))
        scroll.autoresizingMask = [.width, .height]
        scroll.hasVerticalScroller = true
        scroll.borderType = .bezelBorder
        text = NSTextView(frame: scroll.bounds)
        text.isEditable = false
        text.font = NSFont.monospacedSystemFont(ofSize: 11.5, weight: .regular)
        scroll.documentView = text
        content.addSubview(scroll)

        let bar = NSStackView(frame: NSRect(x: 10, y: 12, width: frame.width - 20, height: 26))
        bar.orientation = .horizontal
        bar.spacing = 8
        bar.autoresizingMask = [.width, .maxYMargin]
        for (title, selector) in [
            ("утвердить", #selector(approveGoal)),
            ("ПОЕХАЛИ", #selector(startGoal)),
            ("стоп-кран", #selector(stopGoal)),
            ("обновить", #selector(reloadGoals)),
        ] {
            let button = NSButton(title: title, target: nil, action: selector)
            button.bezelStyle = .rounded
            button.font = NSFont.systemFont(ofSize: 11)
            targetButtons.append((button, selector))
            bar.addArrangedSubview(button)
        }
        content.addSubview(bar)

        status = NSTextField(labelWithString: "")
        status.font = NSFont.systemFont(ofSize: 10.5)
        status.textColor = .secondaryLabelColor
        status.frame = NSRect(x: 12, y: 30, width: frame.width - 24, height: 14)
        status.autoresizingMask = [.width]
        content.addSubview(status)

        super.init()
        window.contentView = content
        window.delegate = self
        for (button, selector) in targetButtons {
            button.target = self
            button.action = selector
        }
        reload()
    }

    func show() {
        window.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
    }

    @objc func reloadGoals() {
        reload()
    }

    func reload() {
        Task { [weak self] in
            guard let self else { return }
            do {
                let json = try await client.goals(workspaceId: workspaceID)
                let parsed = Self.parse(json)
                self.goals = parsed
                let rendered = parsed.map { goal -> String in
                    let status = (goal["status"] as? String) ?? "?"
                    let title = (goal["title"] as? String) ?? "?"
                    let version = ((goal["versions"] as? [[String: Any]])?.last?["version"] as? Int) ?? 1
                    return "[\(status)] \(title)  (v\(version))"
                }
                await MainActor.run {
                    self.text.string = rendered.isEmpty
                        ? "(целей нет — создаются через POST /v1/goals)"
                        : rendered.joined(separator: "\n")
                    self.status.stringValue = "целей: \(parsed.count)"
                }
            } catch {
                await MainActor.run { self.status.stringValue = "ошибка: \(error)" }
            }
        }
    }

    static func parse(_ json: String) -> [[String: Any]] {
        guard
            let data = json.data(using: .utf8),
            let root = try? JSONSerialization.jsonObject(with: data, options: [.fragmentsAllowed])
                as? [String: Any]
        else { return [] }
        return (root["goals"] as? [[String: Any]]) ?? []
    }

    func selectedGoal() -> [String: Any]? {
        let range = text.selectedRange()
        let lines = text.string.components(separatedBy: "\n")
        let prefix = (text.string as NSString).substring(to: min(range.location, text.string.count))
        let index = prefix.components(separatedBy: "\n").count - 1
        guard index >= 0 && index < lines.count && index < goals.count else {
            return goals.first
        }
        return goals[index]
    }

    private func act(_ title: String, _ body: @escaping (DshClient, String) async throws -> String) {
        guard let goal = selectedGoal(), let id = goal["id"] as? String else {
            status.stringValue = "выбери цель в списке"
            return
        }
        Task { [weak self] in
            guard let self else { return }
            do {
                let result = try await body(client, id)
                await MainActor.run { self.status.stringValue = "\(title): \(result.prefix(90))" }
                self.reload()
            } catch {
                await MainActor.run { self.status.stringValue = "\(title) — ошибка: \(error)" }
            }
        }
    }

    @objc func approveGoal() {
        guard let goal = selectedGoal() else { return }
        let version = ((goal["versions"] as? [[String: Any]])?.last?["version"] as? Int) ?? 1
        act("утверждена") { client, id in
            try await client.approveGoal(goalId: id, version: UInt32(version))
        }
    }

    @objc func startGoal() {
        act("ПОЕХАЛИ") { client, id in
            try await client.startGoal(goalId: id)
        }
    }

    @objc func stopGoal() {
        act("стоп-кран") { client, id in
            try await client.stopGoal(goalId: id, reason: "стоп-кран из десктопа")
        }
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
            let chips = workspace.sessions.map {
                "\($0.name)[\(DeskWindow.activityLabel($0.activity))]"
            }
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

// Проверка чата без окна: история -> отправка -> история.
if CommandLine.arguments.contains("--chat-check") {
    Task {
        do {
            let client = try DshClient(baseUrl: base, token: token)
            let sessions = try await client.sessions()
            let options: JSONSerialization.ReadingOptions = [.fragmentsAllowed]
            guard
                let data = sessions.data(using: .utf8),
                let root = try JSONSerialization.jsonObject(with: data, options: options)
                    as? [String: Any],
                let first = (root["sessions"] as? [[String: Any]])?.first,
                let sessionID = first["id"] as? String
            else {
                print("сессий нет")
                exit(4)
            }
            let before = try await client.messages(sessionId: sessionID, afterSeq: 0)
            let beforeCount = ChatWindow.render(before) == "(сообщений нет)" ? 0 : 1
            print("сессия \(sessionID): истории до — \(beforeCount)")
            let sent = try await client.sendToSession(sessionId: sessionID, content: "проверка связи")
            print("отправлено: \(sent.prefix(80))")
            try await Task.sleep(nanoseconds: 1_500_000_000)
            let after = try await client.messages(sessionId: sessionID, afterSeq: 0)
            let text = ChatWindow.render(after)
            print("вид чата после отправки:")
            print(text.split(separator: "\n").prefix(4).joined(separator: "\n"))
            exit(text.contains("проверка связи") ? 0 : 5)
        } catch {
            FileHandle.standardError.write(Data("ошибка: \(error)\n".utf8))
            exit(1)
        }
    }
    RunLoop.main.run()
    exit(0)
}

// Проверка целей без окна: список -> утверждение -> старт -> стоп-кран.
if CommandLine.arguments.contains("--goals-check") {
    Task {
        do {
            let client = try DshClient(baseUrl: base, token: token)
            let workspaces = try await client.boards()
            _ = workspaces
            let overview = try await client.overview()
            guard
                let data = overview.data(using: .utf8),
                let root = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
            else {
                print("обзор недоступен")
                exit(4)
            }
            // Цель может быть в любом воркспейсе: ищем первый, где она есть.
            var found: [String: Any]?
            var workspaceID = ""
            for group in (root["workspaces"] as? [[String: Any]]) ?? [] {
                guard let id = group["id"] as? String else { continue }
                let listed = try await client.goals(workspaceId: id)
                if let goal = GoalsWindow.parse(listed).first {
                    found = goal
                    workspaceID = id
                    break
                }
            }
            _ = workspaceID
            guard let goal = found, let goalID = goal["id"] as? String else {
                print("целей нет")
                exit(4)
            }
            let version = ((goal["versions"] as? [[String: Any]])?.last?["version"] as? Int) ?? 1
            print("цель: \(goal["title"] ?? "?") [\(goal["status"] ?? "?")]")
            let approved = try await client.approveGoal(goalId: goalID, version: UInt32(version))
            print("утверждение: \(approved.contains("approved") ? "ok" : approved.prefix(60))")
            let started = try await client.startGoal(goalId: goalID)
            print("старт: \(started.contains("started") ? "ok" : started.prefix(60))")
            let stopped = try await client.stopGoal(goalId: goalID, reason: "проверка из клиента")
            print("стоп-кран: \(stopped.contains("paused") ? "ok" : stopped.prefix(60))")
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
