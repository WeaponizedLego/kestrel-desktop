<script setup lang="ts">
import { computed, ref } from 'vue'
import type { FolderSummary } from '../bindings/FolderSummary'
import { count, folderContents, folderName } from '../format'
import { placementOf, resultOf, session } from '../session'

/** More rows than this slow the page down, and nobody reads them all. */
const MOST_ROWS = 100

const props = defineProps<{ folders: FolderSummary[] }>()
const search = ref('')
const matches = computed(() => {
  const words = search.value.toLowerCase()
  return props.folders.filter((folder) => folderName(folder.path).toLowerCase().includes(words))
})

function choose(folder: FolderSummary, choice: string) {
  if (choice === 'keep') session.overrides[folder.path] = { type: 'keep' }
  else if (choice === 'suggested') session.overrides[folder.path] = folder.suggestion.placement
  else session.overrides[folder.path] = { type: 'named', folder: resultOf(folder) }
}

function current(folder: FolderSummary) {
  const placement = placementOf(folder)
  if (placement.type === 'keep') return 'keep'
  const suggested = folder.suggestion.placement
  const same = placement.type === 'named' ? suggested.type === 'named' && suggested.folder === placement.folder : true
  return same && !renaming.value.has(folder.path) ? 'suggested' : 'named'
}

const renaming = ref(new Set<string>())
function change(folder: FolderSummary, choice: string) {
  if (choice === 'named') renaming.value.add(folder.path)
  else renaming.value.delete(folder.path)
  choose(folder, choice)
}
</script>

<template>
  <div class="folder-list stack">
    <label>
      Find a folder
      <input v-model="search" type="search">
    </label>
    <ul class="rows">
      <li v-for="folder in matches.slice(0, MOST_ROWS)" :key="folder.path">
        <span class="grow">
          <strong>{{ folderName(folder.path) }}</strong><br>
          <span class="muted">{{ folderContents(folder) }}</span>
        </span>
        <span class="choice">
          <select
            :value="current(folder)"
            :aria-label="`New place for ${folderName(folder.path)}`"
            @change="change(folder, ($event.target as HTMLSelectElement).value)"
          >
            <option value="keep">Keep this name</option>
            <option v-if="folder.suggestion.placement.type !== 'keep'" value="suggested">
              {{ folderName(folder.suggestion.label) }}
            </option>
            <option value="named">Another name</option>
          </select>
          <input
            v-if="current(folder) === 'named'"
            type="text"
            :value="resultOf(folder)"
            :aria-label="`New name for ${folderName(folder.path)}`"
            @input="session.overrides[folder.path] = { type: 'named', folder: ($event.target as HTMLInputElement).value }"
          >
        </span>
      </li>
    </ul>
    <p v-if="matches.length > MOST_ROWS" class="muted">
      Showing {{ MOST_ROWS }} of {{ count(matches.length) }}. Search to find the others.
    </p>
  </div>
</template>
