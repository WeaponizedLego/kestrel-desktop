<script setup lang="ts">
import { open } from '@tauri-apps/plugin-dialog'
import { computed, ref, watch } from 'vue'
import * as backend from '../backend'
import type { Space } from '../bindings/Space'
import { plural, size } from '../format'
import { organise, session } from '../session'

const space = ref<Space | null>(null)
const needed = computed(() => session.overview!.bytes)
const extras = computed(() => (session.keepExtraCopies ? 0 : session.scan!.duplicates.extra_files))
const percent = (bytes: number) => `${space.value ? (100 * bytes) / space.value.total : 0}%`

watch(
  () => session.destination,
  async (path) => (space.value = path ? await backend.space(path) : null),
  { immediate: true },
)

async function browse() {
  const path = await open({ directory: true, title: 'Choose where the new library goes' })
  if (path) session.destination = path
}

const modes = [
  { id: 'copy' as const, name: 'Copy', steps: ['Copies every photo into the new library.', 'Reads each copy back and compares it with the original.', 'Leaves your old folders exactly as they are.'] },
  { id: 'move' as const, name: 'Move', steps: ['Copies and checks every photo, just like Copy.', 'Sets the originals aside on their own drive.', 'Asks you before deleting any original.'] },
]
</script>

<template>
  <main class="page wide">
    <h1>Copy or move</h1>
    <fieldset class="modes">
      <legend class="hidden">Copy or move</legend>
      <label v-for="mode in modes" :key="mode.id" class="card">
        <input v-model="session.mode" type="radio" :value="mode.id">
        <span>
          <strong>{{ mode.name }}</strong>
          <ol><li v-for="step in mode.steps" :key="step">{{ step }}</li></ol>
        </span>
      </label>
    </fieldset>
    <section class="ruled where">
      <div class="grow">
        <h2 id="where">New library goes in</h2>
        <div class="buttons">
          <output class="path" aria-labelledby="where">{{ session.destination || 'No folder chosen yet' }}</output>
          <button type="button" class="quiet" @click="browse">{{ session.destination ? 'Change' : 'Choose a folder' }}</button>
        </div>
      </div>
      <div v-if="space" class="grow">
        <p>Needs {{ size(needed) }}. {{ size(space.free) }} is free.</p>
        <div class="disk" aria-hidden="true">
          <span class="used" :style="{ width: percent(space.total - space.free) }" />
          <span class="added" :style="{ width: percent(needed) }" />
        </div>
      </div>
    </section>
    <div class="actions">
      <span>{{ plural(session.overview!.files, 'photo or video', 'photos and videos') }}.
        <template v-if="extras">{{ plural(extras, 'extra copy is', 'extra copies are') }} left out.</template></span>
      <button type="button" class="primary" :disabled="!session.destination" @click="organise">
        {{ session.mode === 'copy' ? 'Start copying' : 'Start moving' }}
      </button>
    </div>
  </main>
</template>
