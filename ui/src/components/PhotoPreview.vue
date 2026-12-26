<script setup lang="ts">
import { onBeforeUnmount, ref, watch } from 'vue'
import { preview } from '../backend'
import { fileName } from '../format'

const props = defineProps<{ path: string }>()
const url = ref('')

function clear() {
  if (url.value) URL.revokeObjectURL(url.value)
  url.value = ''
}

watch(
  () => props.path,
  async (path) => {
    clear()
    try {
      const jpeg = await preview(path)
      if (path === props.path) url.value = URL.createObjectURL(new Blob([jpeg], { type: 'image/jpeg' }))
    } catch {
      // Videos, HEIC and RAW have no preview. The file name shows instead.
    }
  },
  { immediate: true },
)
onBeforeUnmount(clear)
</script>

<template>
  <img v-if="url" class="photo" :src="url" :alt="fileName(path)">
  <span v-else class="photo">{{ fileName(path) }}</span>
</template>
