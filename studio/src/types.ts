export type Activity = 'tree' | 'services' | 'tests' | 'sessions' | 'team'
export type BottomTab = 'terminal' | 'problems' | 'debug' | 'output' | 'tests'
export type RightTab = 'git' | 'tracker' | 'db' | 'plugins' | 'team'
export type StudioView = 'shell' | 'focus'

export interface ChatMessage {
  author: string
  text: string
  time: string
  type: 'user' | 'agent'
}

export interface Session {
  name: string
  role: string
  status: string
  messages: ChatMessage[]
}

export type SessionsMap = Record<string, Session>

export interface Tab {
  id: string
  type: 'editor' | 'chat' | 'kanban'
  title: string
  icon: string
  file?: string
  session?: string
  modified?: boolean
}

export interface FileInfo {
  name: string
  language: string
  git: string
  lines: number
  content: string
}

export type FilesMap = Record<string, FileInfo>

export interface Goal {
  id: string
  name: string
  progress: number
  status: string
  meta: string
}

export interface TeamMember {
  role: string
  session: string
  status: string
}

export interface Service {
  name: string
  port: number
  status: string
}

export interface KanbanCard {
  id: string
  title: string
  lead: string | null
  action: string | null
}

export interface KanbanColumn {
  key: string
  name: string
  count: number
  dot: string
  cards: KanbanCard[]
}
