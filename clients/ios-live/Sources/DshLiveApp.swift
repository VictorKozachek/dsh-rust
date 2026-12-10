// Мобильный клиент DSH (iOS): «кто работает» на общем ядре через uniffi.
//
// Адрес и токен задаются в настройках приложения (шестерёнка) и хранятся в UserDefaults.
// Поток обновлений — SSE через `watchOverview`, как в десктопном и терминальном клиентах.

import SwiftUI

/// Состояние активности по-русски: технические имена — не для глаз.
func activityLabel(_ activity: String) -> String {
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

// MARK: - Модель

/// Строка списка: воркспейс или сессия.
struct Row: Identifiable {
    let id: String
    let title: String
    let detail: String
    let activity: String?
    let isHeader: Bool
}

/// Наблюдаемое состояние экрана.
@MainActor
final class LiveModel: ObservableObject {
    @Published var rows: [Row] = []
    @Published var summary = "нет связи"
    @Published var error: String?
    @Published var address: String
    @Published var token: String
    @Published var showSettings = false

    private var client: DshClient?
    private var watch: OverviewWatch?

    init() {
        // Окружение приоритетнее сохранённого: так клиент проверяется в симуляторе без ручного ввода.
        let environment = ProcessInfo.processInfo.environment
        address = environment["DSH_ADDRESS"]
            ?? UserDefaults.standard.string(forKey: "dsh.address")
            ?? "http://127.0.0.1:7900"
        token = environment["DSH_TOKEN"]
            ?? UserDefaults.standard.string(forKey: "dsh.token")
            ?? ""
    }

    func connect() {
        disconnect()
        guard !token.isEmpty else {
            error = "нужен токен: bin/dsh-board.sh token"
            return
        }
        UserDefaults.standard.set(address, forKey: "dsh.address")
        UserDefaults.standard.set(token, forKey: "dsh.token")
        do {
            let client = try DshClient(baseUrl: address, token: token)
            self.client = client
            self.watch = client.watchOverview(listener: Listener(model: self))
            summary = "поток обновлений"
            error = nil
        } catch {
            self.error = "не подключиться: \(error)"
        }
    }

    func disconnect() {
        watch?.stop()
        watch = nil
        client = nil
    }

    /// Применить кадр обзора.
    func apply(_ json: String) {
        guard
            let data = json.data(using: .utf8),
            let root = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
        else { return }
        let total = root["sessions_total"] as? Int ?? 0
        let counts = (root["counts"] as? [String: Int]) ?? [:]
        summary = "сессий \(total) · думают \(counts["thinking"] ?? 0) · инструменты \(counts["running"] ?? 0)"

        var rows: [Row] = []
        let workspaces = (root["workspaces"] as? [[String: Any]]) ?? []
        for workspace in workspaces {
            let name = (workspace["name"] as? String) ?? "?"
            let sessions = (workspace["sessions"] as? [[String: Any]]) ?? []
            guard !sessions.isEmpty else { continue }
            rows.append(Row(id: "ws-\(name)", title: name, detail: "", activity: nil, isHeader: true))
            for session in sessions {
                rows.append(
                    Row(
                        id: (session["id"] as? String) ?? UUID().uuidString,
                        title: (session["name"] as? String) ?? "?",
                        detail: (session["role"] as? String) ?? "",
                        activity: (session["activity"] as? String) ?? "idle",
                        isHeader: false
                    )
                )
            }
        }
        self.rows = rows
    }
}

/// Слушатель потока: кадры приходят с фонового потока, экран обновляем на главном.
final class Listener: OverviewListener {
    private weak var model: LiveModel?

    init(model: LiveModel) {
        self.model = model
    }

    func onOverview(snapshotJson: String) {
        Task { @MainActor [weak model] in model?.apply(snapshotJson) }
    }

    func onError(code: String, detail: String) {
        Task { @MainActor [weak model] in model?.error = "поток прерван [\(code)]" }
    }
}

// MARK: - Экран

struct ContentView: View {
    @StateObject private var model = LiveModel()

    var body: some View {
        NavigationStack {
            List {
                Section {
                    Text(model.summary).font(.footnote).foregroundStyle(.secondary)
                }
                ForEach(model.rows) { row in
                    if row.isHeader {
                        Text(row.title).font(.headline)
                    } else {
                        HStack {
                            Circle()
                                .fill(color(row.activity ?? "idle"))
                                .frame(width: 8, height: 8)
                            Text(row.title)
                            Spacer()
                            VStack(alignment: .trailing, spacing: 2) {
                                if !row.detail.isEmpty {
                                    Text(row.detail).font(.caption2).foregroundStyle(.secondary)
                                }
                                Text(activityLabel(row.activity ?? "idle"))
                                    .font(.caption)
                                    .foregroundStyle(color(row.activity ?? "idle"))
                            }
                        }
                    }
                }
                if let error = model.error {
                    Text(error).font(.footnote).foregroundStyle(.red)
                }
            }
            .navigationTitle("DSH — кто работает")
            .toolbar {
                Button("Обновить") { model.connect() }
                Button("Настройки") { model.showSettings = true }
            }
            .sheet(isPresented: $model.showSettings) {
                Form {
                    TextField("Адрес", text: $model.address)
                    TextField("Токен", text: $model.token)
                    Button("Подключиться") {
                        model.connect()
                        model.showSettings = false
                    }
                }
            }
        }
        .onAppear { model.connect() }
    }

    private func color(_ activity: String) -> Color {
        switch activity {
        case "thinking": return .purple
        case "running": return .blue
        case "editing": return .orange
        case "done": return .green
        default: return .gray
        }
    }
}

@main
struct DshLiveApp: App {
    var body: some Scene {
        WindowGroup {
            ContentView()
        }
    }
}
