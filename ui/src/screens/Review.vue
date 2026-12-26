<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import * as backend from '../backend'
import PhotoPreview from '../components/PhotoPreview.vue'
import { count, folderContents, folderName } from '../format'
import { placementOf, screen, session } from '../session'

const FIRST_PHOTOS = 6
const MORE_PHOTOS = 60

const folders = session.overview!.folders.filter((folder) => folder.group === 'unclear')
const index = ref(0)
const folder = computed(() => folders[index.value]!)
const photos = ref<string[]>([])
const shown = ref(FIRST_PHOTOS)
const choice = ref<'keep' | 'by_month' | 'named'>('keep')
const name = ref('')

watch(
  folder,
  async (now) => {
    const placement = placementOf(now)
    choice.value = placement.type
    name.value = placement.type === 'named' ? placement.folder : ''
    shown.value = FIRST_PHOTOS
    photos.value = []
    const found = await backend.photosIn(now.path)
    if (now === folder.value) photos.value = found
  },
  { immediate: true },
)

function next() {
  session.overrides[folder.value.path] =
    choice.value === 'named' ? { type: 'named', folder: name.value } : { type: choice.value }
  if (index.value + 1 < folders.length) index.value++
  else screen.value = 'folders'
}
</script>

<template>
  <main class="split">
    <section class="page">
      <div>
        <p class="muted">Folder {{ count(index + 1) }} of {{ count(folders.length) }}</p>
        <h1>{{ folderName(folder.path) }}</h1>
        <p class="muted">{{ folderContents(folder) }}</p>
      </div>
      <div class="photos three"><PhotoPreview v-for="path in photos.slice(0, shown)" :key="path" :path="path" /></div>
      <div v-if="photos.length > shown">
        <button type="button" class="link" @click="shown += MORE_PHOTOS">Show more of {{ count(photos.length) }}</button>
      </div>
    </section>
    <form class="side" @submit.prevent="next">
      <h2>What should happen to this folder?</h2>
      <fieldset class="plain">
        <legend class="hidden">New place</legend>
        <label class="card"><input v-model="choice" type="radio" value="keep"><span><strong>Keep it together</strong><br>Stays one folder, with the name it has.</span></label>
        <label class="card"><input v-model="choice" type="radio" value="by_month"><span><strong>Split it by month</strong><br>Photos without a date go to “Unknown date”.</span></label>
        <label class="card"><input v-model="choice" type="radio" value="named"><span><strong>Rename it</strong><br>Keeps the photos together under a new name.</span></label>
      </fieldset>
      <label v-if="choice === 'named'">New name<input v-model="name" type="text" required placeholder="For example: Grandad’s album"></label>
      <div class="stack last">
        <button type="submit" class="primary">{{ index + 1 < folders.length ? 'Next folder' : 'Done' }}</button>
        <button type="button" class="quiet" @click="screen = 'folders'">Skip the rest, keep their names</button>
      </div>
    </form>
  </main>
</template>
