export const FILES = {
  'backend/service1/src/main.go': {
    name: 'main.go', language: 'Go', git: 'clean', lines: 15,
    content: `package main

import (
    "fmt"
    "net/http"
)

func main() {
    handler := &OrderHandler{}
    http.HandleFunc("/orders", handler.CreateOrder)
    fmt.Println("Starting server on :8080")
    http.ListenAndServe(":8080", nil)
}`
  },
  'backend/service1/src/handler.go': {
    name: 'handler.go', language: 'Go', git: 'modified', lines: 21,
    content: `package main

import (
    "encoding/json"
    "net/http"
)

type OrderHandler struct {
    service OrderService
}

func (h *OrderHandler) CreateOrder(w http.ResponseWriter, r *http.Request) {
    var req CreateOrderRequest
    if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
        http.Error(w, err.Error(), http.StatusBadRequest)
        return
    }
    order, err := h.service.Create(r.Context(), req)
    // TODO: добавить валидацию
    json.NewEncoder(w).Encode(order)
}`
  },
  'backend/service1/src/model.go': {
    name: 'model.go', language: 'Go', git: 'added', lines: 12,
    content: `package main

type CreateOrderRequest struct {
    UserID string
    Items  []OrderItem
}

type OrderItem struct {
    SKU      string
    Quantity int
}`
  },
  'backend/service1/go.mod': {
    name: 'go.mod', language: 'Go Module', git: 'clean', lines: 5,
    content: `module github.com/ozon/service1

go 1.21

require github.com/lib/pq v1.10.9`
  },
  'backend/service1/team/rules/code-style.md': {
    name: 'code-style.md', language: 'Markdown', git: 'clean', lines: 8,
    content: `# Code Style

- Используйте gofmt для форматирования
- Именование: camelCase для приватных, PascalCase для публичных
- Все ошибки обрабатываются явно
- Комментарии к экспортируемым функциям обязательны`
  },
  'backend/service1/team/rules/review-checklist.md': {
    name: 'review-checklist.md', language: 'Markdown', git: 'clean', lines: 6,
    content: `# Review Checklist

- [ ] Тесты покрывают новый код
- [ ] Нет антипаттернов
- [ ] Обработка ошибок корректна
- [ ] Документация обновлена`
  },
  'backend/service1/team/skills/test-generation.md': {
    name: 'test-generation.md', language: 'Markdown', git: 'clean', lines: 5,
    content: `# Test Generation Skill

Генерирует табличные тесты для Go-функций.
Использует testify/assert.
Покрывает happy path и error cases.`
  },
  'backend/service1/team/skills/endpoint-scaffold.md': {
    name: 'endpoint-scaffold.md', language: 'Markdown', git: 'clean', lines: 5,
    content: `# Endpoint Scaffold Skill

Создаёт handler + валидацию + тест для нового endpoint.
Следует структуре проекта.`
  }
};

export const SESSIONS = {
  'analyst': { name: 'Аналитик', role: 'analyst', status: 'active', messages: [
    { author: 'Вы', text: 'Проанализируй требования к endpoint создания заказа', time: '10:00', type: 'user' },
    { author: 'Аналитик', text: 'Изучил требования. Нужен endpoint POST /orders с валидацией полей UserID и Items.', time: '10:01', type: 'agent' },
    { author: 'Вы', text: 'Согласен. Подготовь задачи для команды', time: '10:02', type: 'user' },
    { author: 'Аналитик', text: 'Создал 3 задачи: ORD-123 (endpoint), ORD-124 (валидация), ORD-125 (тесты).', time: '10:03', type: 'agent' }
  ]},
  'manager': { name: 'Менеджер', role: 'manager', status: 'idle', messages: [
    { author: 'Вы', text: 'Какой статус по цели "Order API"?', time: '09:30', type: 'user' },
    { author: 'Менеджер', text: 'Цель выполнена на 60%. ORD-123 в работе, ORD-124 в review, ORD-125 в бэклоге.', time: '09:31', type: 'agent' }
  ]},
  'orchestrator': { name: 'Оркестратор', role: 'orchestrator', status: 'idle', messages: [
    { author: 'Оркестратор', text: 'Получил задачи от аналитика. Назначаю ORD-123 на исполнителя.', time: '10:05', type: 'agent' },
    { author: 'Оркестратор', text: 'ORD-124 передана ревьюверу. ORD-125 ждёт свободного исполнителя.', time: '10:15', type: 'agent' }
  ]},
  'executor': { name: 'Исполнитель', role: 'executor', status: 'running', messages: [
    { author: 'Оркестратор', text: 'ORD-123: реализовать endpoint POST /orders', time: '10:05', type: 'agent' },
    { author: 'Исполнитель', text: 'Начал работу. Создаю handler.go и model.go.', time: '10:06', type: 'agent' },
    { author: 'Исполнитель', text: 'Handler готов. Добавляю валидацию запроса.', time: '10:20', type: 'agent' },
    { author: 'Вы', text: 'Добавь проверку на пустой UserID', time: '10:22', type: 'user' },
    { author: 'Исполнитель', text: 'Добавил проверку. Готово к ревью.', time: '10:23', type: 'agent' }
  ]},
  'reviewer': { name: 'Ревьювер', role: 'reviewer', status: 'active', messages: [
    { author: 'Оркестратор', text: 'ORD-124: проверить валидацию запроса', time: '10:15', type: 'agent' },
    { author: 'Ревьювер', text: 'Смотрю код. Нужно добавить тест на пустой UserID.', time: '10:18', type: 'agent' }
  ]},
  'tester': { name: 'Тестировщик', role: 'tester', status: 'idle', messages: [
    { author: 'Оркестратор', text: 'ORD-125: протестировать endpoint', time: '10:25', type: 'agent' },
    { author: 'Тестировщик', text: 'Жду готовности endpoint. Начну с функциональных тестов.', time: '10:26', type: 'agent' }
  ]}
};

export const KANBAN_COLUMNS = [
  { key: 'backlog', name: 'БЭКЛОГ', count: 17, dot: '#7f849c', cards: [
    { id: '#K-024', title: 'Автопилот проекта: концепт → команда → карточки → работа', lead: null, action: '→ В работу' },
    { id: '#K-025', title: 'Реестр сессий: роль в воркспейсе, переиспользование, TTL, статусы', lead: null, action: '→ В работу' },
    { id: '#K-026', title: 'Лёгкий summary сессий, busy-семантика и correlation_id', lead: null, action: '→ В работу' },
    { id: '#K-027', title: 'Ресурсные классы, admission control и изоляция сборок', lead: null, action: '→ В работу' },
    { id: '#K-029', title: 'Единый реестр метрик и атрибуция стоимости', lead: null, action: '→ В работу' },
    { id: '#K-030', title: 'Гейты с владельцем и SLA, шаблоны карточек, claim по роли и NACK', lead: null, action: '→ В работу' }
  ]},
  { key: 'todo', name: 'НУЖНО СДЕЛАТЬ', count: 0, dot: '#cba6f7', cards: [] },
  { key: 'in-progress', name: 'В РАБОТЕ', count: 4, dot: '#89b4fa', cards: [
    { id: '#K-003', title: 'LLM-провайдер OpenAI-совместимый (SSE) + MockProvider', lead: 'worker-lim', action: null },
    { id: '#K-028', title: 'Политики вместо approval-промптов и дежурный агент', lead: 'lead (solo)', action: null },
    { id: '#K-038', title: 'Межворкспейсный доступ: AccessRequest по вертикали, capability с TTL, анти-спам', lead: 'lead (solo)', action: null },
    { id: '#K-039', title: 'SRE-сессия хоста: детерминированные проверки и ограниченная remediation', lead: 'lead (solo)', action: null }
  ]},
  { key: 'review', name: 'НА РЕВЬЮ', count: 1, dot: '#cba6f7', cards: [
    { id: '#K-001', title: 'Каркас workspace: крейты, доменные типы, CI', lead: 'worker-scaff...', action: null }
  ]},
  { key: 'testing', name: 'ТЕСТИРОВАНИЕ', count: 0, dot: '#f9e2af', cards: [] },
  { key: 'ready-merge', name: 'ГОТОВО К СЛИЯНИЮ', count: 0, dot: '#a6e3a1', cards: [] },
  { key: 'merged', name: 'ВЛИТО', count: 16, dot: '#a6e3a1', cards: [
    { id: '#K-002', title: 'Конфиг: TOML + env + пути, dsh config show', lead: 'lead (solo)', action: null },
    { id: '#K-004', title: 'Инструменты: read_file / write_file / list_dir + path-policy', lead: 'lead (solo)', action: null },
    { id: '#K-005', title: 'Агентский цикл: tool-calling + команда dsh run', lead: 'lead (solo)', action: null },
    { id: '#K-006', title: 'Журнал сессии: сегменты, потоковое чтение, чекпоинты, бюджеты памяти', lead: 'lead (solo)', action: null },
    { id: '#K-007', title: 'dsh sessions и dsh resume, журналирование хода в CLI', lead: 'lead (solo)', action: null },
    { id: '#K-010', title: 'Демон dsh serve: протокол v1, асинхронные сессии, планировщик', lead: 'lead (solo)', action: null },
    { id: '#K-011', title: 'dsh-client (Rust) и работа CLI через демон (--remote)', lead: 'lead (solo)', action: null },
    { id: '#K-014', title: 'Пресеты сессий: версии, применение, создание сессии из пресета', lead: 'lead (solo)', action: null }
  ]},
  { key: 'blocked', name: 'ЗАБЛОКИРОВАНО', count: 0, dot: '#f38ba8', cards: [] }
];

export const SERVICES = [
  { name: 'Service1', port: 8080, status: 'running' },
  { name: 'Service2', port: 8081, status: 'stopped' },
  { name: 'Postgres', port: 5432, status: 'running' },
  { name: 'Redis', port: 6379, status: 'running' }
];

export const TEST_TREE = [
  { name: 'github.com/ozon/service1/src', type: 'package', status: 'failed', duration: '2.14s', children: [
    { name: 'TestMain', type: 'test', status: 'passed', duration: '0.00s' },
    { name: 'TestOrderHandler_CreateOrder', type: 'test', status: 'failed', duration: '1.82s',
      reason: 'handler_test.go:42: ожидался статус 201, получен 400 (пустой UserID не отклонён)' },
    { name: 'TestOrderHandler_CreateOrder_InvalidBody', type: 'test', status: 'passed', duration: '0.12s' },
    { name: 'TestOrderHandler_CreateOrder_Valid', type: 'test', status: 'passed', duration: '0.20s' }
  ]},
  { name: 'github.com/ozon/service1/src/model', type: 'package', status: 'passed', duration: '0.45s', children: [
    { name: 'TestCreateOrderRequest_Validate', type: 'test', status: 'passed', duration: '0.22s' },
    { name: 'TestOrderItem_Quantity', type: 'test', status: 'passed', duration: '0.23s' }
  ]},
  { name: 'github.com/ozon/service1/tests/integration', type: 'package', status: 'running', duration: '—', children: [
    { name: 'TestOrderFlow', type: 'test', status: 'running', duration: '—' },
    { name: 'TestOrderFlow_DB', type: 'test', status: 'skipped', duration: '—' }
  ]}
];

export const TEAM = [
  { role: 'Оркестратор', session: 'orchestrator', status: 'idle' },
  { role: 'Исполнитель', session: 'executor', status: 'running' },
  { role: 'Ревьювер', session: 'reviewer', status: 'active' },
  { role: 'Тестировщик', session: 'tester', status: 'idle' }
];

export const GOALS = [
  { id: 'G-001', name: 'MVP Order API', progress: 100, status: 'done', meta: 'Версия 0.1 · завершена' },
  { id: 'G-002', name: 'Валидация заказов', progress: 75, status: 'active', meta: 'ORD-124 в review' },
  { id: 'G-003', name: 'Покрытие тестами ≥ 80%', progress: 45, status: 'active', meta: '42 unit, 12 integration' },
  { id: 'G-004', name: 'Интеграция с 1С', progress: 20, status: 'blocked', meta: 'ждёт доступа к 1С' },
  { id: 'G-005', name: 'Нагрузочное тестирование', progress: 0, status: 'blocked', meta: 'заблокировано G-004' }
];

// Git-статус
export const GIT_STATUS = {
  branch: 'feat/order-endpoint',
  ahead: 2,
  behind: 0,
  dirty: true,
  files: [
    { status: 'M', path: 'backend/service1/src/handler.go' },
    { status: 'A', path: 'backend/service1/src/model.go' },
    { status: 'M', path: 'backend/service1/go.mod' },
    { status: 'D', path: 'backend/service1/legacy/old_handler.go' }
  ]
};

// Внешний трекер
export const TRACKER_ISSUES = [
  { key: 'ORD-123', title: 'Endpoint для создания заказа', status: 'In Progress', assignee: '@exec', priority: 'High' },
  { key: 'ORD-124', title: 'Валидация запроса', status: 'In Review', assignee: '@review', priority: 'High' },
  { key: 'ORD-125', title: 'Тесты для endpoint', status: 'Backlog', assignee: '—', priority: 'Medium' },
  { key: 'ORD-126', title: 'Документация API', status: 'Backlog', assignee: '—', priority: 'Low' }
];

// БД
export const DB_CONNECTIONS = [
  { name: 'prod', access: 'read', status: 'running' },
  { name: 'staging', access: 'read/write', status: 'running' },
  { name: 'local', access: 'read/write', status: 'idle' }
];

// Плагины
export const PLUGINS = [
  { name: 'dsh-kanban', status: 'active' },
  { name: 'dsh-memory', status: 'active' },
  { name: 'git-integration', status: 'active' },
  { name: 'tracker-sync', status: 'active' },
  { name: 'db-explorer', status: 'active' }
];
