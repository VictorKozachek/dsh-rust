import type { Activity, BottomTab, RightTab } from './types'

export type ModeId =
  | 'developer'
  | 'dispatcher'
  | 'reviewer'
  | 'verifier'
  | 'manager'
  | 'analyst'
  | 'designer'
  | 'sre'

export interface ModeConfig {
  id: ModeId
  label: string
  icon: string
  activities: Activity[]
  defaultActivity: Activity
  rightTabs: RightTab[]
  bottomTabs: BottomTab[]
}

export const MODES: ModeConfig[] = [
  {
    id: 'developer',
    label: 'Разработчик',
    icon: '💻',
    activities: ['tree', 'services', 'tests', 'sessions', 'team'],
    defaultActivity: 'tree',
    rightTabs: ['git', 'tracker', 'db', 'plugins', 'team'],
    bottomTabs: ['terminal', 'problems', 'debug', 'output', 'tests'],
  },
  {
    id: 'dispatcher',
    label: 'Оркестратор',
    icon: '🧭',
    activities: ['tree', 'services', 'tests', 'sessions', 'team'],
    defaultActivity: 'team',
    rightTabs: ['tracker', 'git', 'plugins', 'team'],
    bottomTabs: ['output', 'tests', 'problems'],
  },
  {
    id: 'reviewer',
    label: 'Ревьювер',
    icon: '🔍',
    activities: ['tree', 'tests', 'sessions', 'team'],
    defaultActivity: 'tree',
    rightTabs: ['git', 'tracker', 'plugins'],
    bottomTabs: ['problems', 'tests', 'output'],
  },
  {
    id: 'verifier',
    label: 'Тестировщик',
    icon: '🧪',
    activities: ['tests', 'services', 'sessions', 'team'],
    defaultActivity: 'tests',
    rightTabs: ['tracker', 'plugins', 'team'],
    bottomTabs: ['tests', 'output', 'problems'],
  },
  {
    id: 'manager',
    label: 'Менеджер',
    icon: '📊',
    activities: ['team', 'sessions', 'services', 'tests'],
    defaultActivity: 'team',
    rightTabs: ['tracker', 'plugins', 'team'],
    bottomTabs: ['output'],
  },
  {
    id: 'analyst',
    label: 'Аналитик',
    icon: '📐',
    activities: ['tree', 'sessions', 'team'],
    defaultActivity: 'sessions',
    rightTabs: ['tracker', 'plugins', 'team'],
    bottomTabs: ['output'],
  },
  {
    id: 'designer',
    label: 'Дизайнер',
    icon: '🎨',
    activities: ['tree', 'sessions', 'team'],
    defaultActivity: 'tree',
    rightTabs: ['plugins', 'team'],
    bottomTabs: ['output'],
  },
  {
    id: 'sre',
    label: 'SRE',
    icon: '🛡',
    activities: ['services', 'sessions', 'team'],
    defaultActivity: 'services',
    rightTabs: ['plugins', 'team'],
    bottomTabs: ['output', 'problems'],
  },
]

export const DEFAULT_MODE_ID: ModeId = 'developer'

export function findMode(id: ModeId): ModeConfig {
  return MODES.find((mode) => mode.id === id) ?? MODES[0]
}
