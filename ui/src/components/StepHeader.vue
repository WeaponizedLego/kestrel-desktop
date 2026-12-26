<script setup lang="ts">
import { computed } from 'vue'
import { type Screen, openFolders, progress, screen, session } from '../session'

const steps: { name: string; screens: Screen[] }[] = [
  { name: 'Choose', screens: ['choose'] },
  { name: 'Duplicates', screens: ['duplicates'] },
  { name: 'Folders', screens: ['folders', 'review'] },
  { name: 'Organise', screens: ['organise', 'working'] },
  { name: 'Finish', screens: ['finish'] },
]
const current = computed(() => steps.findIndex((step) => step.screens.includes(screen.value)))

/** Only back to a step whose answers can still change something. */
const canOpen = (index: number) =>
  index < current.value && !progress.value && screen.value !== 'finish' && session.scan !== null

function open(screenName: Screen) {
  if (screenName === 'folders') void openFolders()
  else screen.value = screenName
}
</script>

<template>
  <header class="steps">
    <strong>Kestrel</strong>
    <nav aria-label="Steps">
      <button
        v-for="(step, index) in steps"
        :key="step.name"
        type="button"
        :aria-current="index === current ? 'step' : undefined"
        :disabled="index !== current && !canOpen(index)"
        @click="index !== current && open(step.screens[0]!)"
      >
        {{ step.name }}
      </button>
    </nav>
  </header>
</template>
