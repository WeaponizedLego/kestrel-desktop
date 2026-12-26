// What the user has chosen so far, shared by the screens.
import { computed, reactive, ref } from 'vue'
import * as backend from './backend'
import type { OnProgress } from './backend'
import type { Choices } from './bindings/Choices'
import type { FolderGroup } from './bindings/FolderGroup'
import type { FolderOverview } from './bindings/FolderOverview'
import type { FolderSummary } from './bindings/FolderSummary'
import type { Mode } from './bindings/Mode'
import type { Placement } from './bindings/Placement'
import type { Progress } from './bindings/Progress'
import type { ScanResult } from './bindings/ScanResult'
import type { SimilarPhoto } from './bindings/SimilarPhoto'

export type Screen = 'choose' | 'duplicates' | 'folders' | 'review' | 'organise' | 'working' | 'finish'
export type GroupChoice = 'use' | 'keep'

const fresh = () => ({
  scan: null as ScanResult | null,
  keepExtraCopies: false,
  /** null until the user asks to look for them. */
  similar: null as SimilarPhoto[][] | null,
  /** Per similar set, the only photo to keep. Sets not listed keep them all. */
  onlyKeep: {} as Record<number, string>,
  overview: null as FolderOverview | null,
  groups: { fine: 'keep', missing_year: 'use', camera_name: 'use', unclear: 'keep' } as Record<FolderGroup, GroupChoice>,
  /** Folders the user decided on one by one. */
  overrides: {} as Record<string, Placement>,
  mode: 'copy' as Mode,
  destination: '',
})

export const session = reactive(fresh())
export const screen = ref<Screen>('choose')
export const jobId = ref<number | null>(null)
export const progress = ref<Progress | null>(null)
export const error = ref('')

export function startOver() {
  Object.assign(session, fresh())
  jobId.value = null
  screen.value = 'choose'
}

export function placementOf(folder: FolderSummary): Placement {
  const chosen = session.overrides[folder.path]
  if (chosen) return chosen
  return session.groups[folder.group] === 'use' ? folder.suggestion.placement : { type: 'keep' }
}

/** The folder name after organising, as text. */
export function resultOf(folder: FolderSummary) {
  const placement = placementOf(folder)
  if (placement.type === 'named') return placement.folder
  if (placement.type === 'keep') return folder.path
  return folder.suggestion.placement.type === 'by_month' ? folder.suggestion.label : 'Folders by month'
}

export const leftOut = computed(() =>
  Object.entries(session.onlyKeep).flatMap(([set, keep]) =>
    (session.similar?.[Number(set)] ?? []).map((photo) => photo.path).filter((path) => path !== keep),
  ),
)

export function choices(): Choices {
  const placements = Object.fromEntries((session.overview?.folders ?? []).map((folder) => [folder.path, placementOf(folder)]))
  return { placements, keep_extra_copies: session.keepExtraCopies, left_out: leftOut.value }
}

/** Runs one long task, showing its progress and any error. Returns undefined if it failed. */
export async function work<T>(task: (onProgress: OnProgress) => Promise<T>): Promise<T | undefined> {
  error.value = ''
  progress.value = { phase: 'finding', done: 0, total: null, current: null }
  try {
    return await task((update) => {
      if (progress.value) progress.value = update
    })
  } catch (problem) {
    error.value = String(problem)
    return undefined
  } finally {
    progress.value = null
  }
}

export async function openFolders() {
  const overview = await work(() => backend.folders(choices()))
  if (!overview) return
  session.overview = overview
  screen.value = 'folders'
}

/** Runs or continues a job. The result is on the finish screen either way. */
export async function runJob(id: number) {
  jobId.value = id
  screen.value = 'working'
  await work((onProgress) => backend.runJob(id, onProgress))
  screen.value = 'finish'
}

export async function organise() {
  screen.value = 'working'
  const id = await work((onProgress) => backend.createJob(session.mode, session.destination, choices(), onProgress))
  if (id === undefined) screen.value = 'organise'
  else await runJob(id)
}
