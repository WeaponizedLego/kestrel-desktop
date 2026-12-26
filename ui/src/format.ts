import type { FolderSummary } from './bindings/FolderSummary'

const numbers = new Intl.NumberFormat('en')
const dates = new Intl.DateTimeFormat('en-GB', { day: 'numeric', month: 'long', year: 'numeric' })

export const count = (value: number) => numbers.format(value)

/** `1 folder`, `2 folders`. */
export const plural = (value: number, one: string, many = `${one}s`) => `${count(value)} ${value === 1 ? one : many}`

export function size(bytes: number) {
  const units = ['bytes', 'KB', 'MB', 'GB', 'TB']
  let unit = 0
  while (bytes >= 1000 && unit < units.length - 1) {
    bytes /= 1000
    unit++
  }
  return `${numbers.format(Number(bytes.toFixed(bytes < 10 && unit > 1 ? 1 : 0)))}\u00a0${units[unit]}`
}

export const day = (date: string) => dates.format(new Date(date))

/** `2004/2004-07` as people read it. */
export const folderName = (path: string) => path.split('/').join(' / ') || 'The folder itself'

export const fileName = (path: string) => path.split('/').at(-1) ?? path

export function folderContents(folder: FolderSummary) {
  const parts = [folder.photos && plural(folder.photos, 'photo'), folder.videos && plural(folder.videos, 'video')]
  const files = parts.filter(Boolean).join(', ') || 'Only edits'
  if (!folder.first || !folder.last) return `${files}. No dates`
  const range = folder.first === folder.last ? day(folder.first) : `${day(folder.first)} to ${day(folder.last)}`
  return `${files}. ${range}${folder.undated ? `. ${count(folder.undated)} without a date` : ''}`
}
