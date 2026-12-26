<script setup lang="ts">
import { onBeforeUnmount, ref } from 'vue'
import PhotoPreview from '../components/PhotoPreview.vue'
import ProgressPanel from '../components/ProgressPanel.vue'
import type { CurrentFile } from '../bindings/CurrentFile'
import { folderName } from '../format'
import { progress } from '../session'

// Slower than the counter, so a photo stays long enough to recognise.
const shown = ref<CurrentFile | null>(null)
const show = () => (shown.value = progress.value?.current ?? shown.value)
const timer = setInterval(show, 1500)
onBeforeUnmount(() => clearInterval(timer))
</script>

<template>
  <main class="page">
    <ProgressPanel>
      <div v-if="shown" class="now">
        <PhotoPreview :path="shown.from" />
        <p><span class="muted">Working on</span><br>{{ folderName(shown.from) }}<br><span class="muted">to {{ folderName(shown.to) }}</span></p>
      </div>
      <p class="muted">
        You can stop and continue later. If the power goes or a drive is unplugged, Kestrel continues from the last
        finished file.
      </p>
    </ProgressPanel>
  </main>
</template>
