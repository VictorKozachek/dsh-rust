import { invoke } from '@tauri-apps/api/core'

export type StorageBackend = 'file' | 'browser' | 'none'

const LOCAL_KEY = 'ds-studio-store-v1'

function isTauri(): boolean {
  return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window
}

function parse<T>(raw: string | null): T | null {
  if (!raw) return null
  try { return JSON.parse(raw) as T } catch { return null }
}

export async function loadStore<T>(): Promise<{ data: T | null; backend: StorageBackend }> {
  if (isTauri()) {
    try {
      const raw = await invoke<string | null>('load_store')
      const data = parse<T>(raw)
      if (data) return { data, backend: 'file' }
    } catch {
      // fall through to browser storage
    }
  }
  try {
    const data = parse<T>(localStorage.getItem(LOCAL_KEY))
    if (data) return { data, backend: 'browser' }
  } catch {
    // storage may be unavailable
  }
  return { data: null, backend: isTauri() ? 'file' : 'browser' }
}

export async function saveStore<T>(value: T): Promise<StorageBackend> {
  const raw = JSON.stringify(value)
  if (isTauri()) {
    try {
      await invoke('save_store', { contents: raw })
      return 'file'
    } catch {
      // fall through to browser storage
    }
  }
  try {
    localStorage.setItem(LOCAL_KEY, raw)
    return 'browser'
  } catch {
    return 'none'
  }
}
