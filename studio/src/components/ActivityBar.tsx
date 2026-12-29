import type { Activity } from '../types'

const ITEMS: { id: Activity; title: string; icon: string; badge?: string }[] = [
  { id: 'tree', title: 'Дерево проекта', icon: '🗂' },
  { id: 'services', title: 'Сервисы', icon: '🌳' },
  { id: 'tests', title: 'Тесты', icon: '🧪' },
  { id: 'sessions', title: 'Сессии', icon: '🧠', badge: '6' },
  { id: 'team', title: 'Команда и цели', icon: '👥' },
]

interface Props {
  active: Activity
  activities: Activity[]
  onChange: (activity: Activity) => void
}

export function ActivityBar({ active, activities, onChange }: Props) {
  return (
    <nav className="activity-bar" aria-label="Разделы">
      {ITEMS.filter((item) => activities.includes(item.id)).map((item) => (
        <div
          key={item.id}
          className={`activity-icon ${active === item.id ? 'active' : ''}`}
          title={item.title}
          onClick={() => onChange(item.id)}
        >
          {item.icon}
          {item.badge && <span className="badge-count">{item.badge}</span>}
        </div>
      ))}
    </nav>
  )
}
