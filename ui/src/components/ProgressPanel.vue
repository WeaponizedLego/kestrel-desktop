<script setup lang="ts">
import { computed } from 'vue'
import type { Phase } from '../bindings/Phase'
import { cancel } from '../backend'
import { count } from '../format'
import { progress } from '../session'

const titles: Record<Phase, string> = {
  finding: 'Finding photos and videos',
  dating: 'Reading when they were taken',
  comparing_files: 'Looking for exact copies',
  comparing_pictures: 'Looking for similar photos',
  planning: 'Preparing the new folders',
  copying: 'Copying and checking files',
  setting_aside: 'Setting the originals aside',
  deleting: 'Checking once more and deleting originals',
  restoring: 'Putting the originals back',
}
const percent = computed(() => {
  const now = progress.value
  return now?.total ? Math.floor((100 * now.done) / now.total) : null
})
</script>

<template>
  <section v-if="progress" class="stack" aria-live="polite">
    <h2>{{ titles[progress.phase] }}</h2>
    <progress :value="percent ?? undefined" max="100" :aria-label="titles[progress.phase]" />
    <p class="numbers">
      {{ count(progress.done) }}<template v-if="progress.total !== null"> of {{ count(progress.total) }}</template> files
    </p>
    <slot />
    <div><button type="button" class="quiet" @click="cancel()">Stop</button></div>
  </section>
</template>
