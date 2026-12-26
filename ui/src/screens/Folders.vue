<script setup lang="ts">
import { computed, ref } from 'vue'
import type { FolderGroup } from '../bindings/FolderGroup'
import FolderList from '../components/FolderList.vue'
import PhotoPreview from '../components/PhotoPreview.vue'
import * as backend from '../backend'
import { count, folderName, plural } from '../format'
import { resultOf, screen, session } from '../session'

const overview = computed(() => session.overview!)
const inGroup = (group: FolderGroup) => overview.value.folders.filter((folder) => folder.group === group)
const fine = computed(() => inGroup('fine').length)
const unclear = computed(() => inGroup('unclear'))
const piles = computed(() =>
  [
    { id: 'missing_year' as const, title: 'have a good name but no year', one: 'has a good name but no year', use: 'Add the year' },
    { id: 'camera_name' as const, title: 'were named by a camera or computer', one: 'was named by a camera or computer', use: 'Use better names' },
  ]
    .map((pile) => ({ ...pile, folders: inGroup(pile.id) }))
    .filter((pile) => pile.folders.length > 0),
)
const open = ref('')
const toggle = (id: string) => (open.value = open.value === id ? '' : id)

const changed = computed(() => overview.value.folders.filter((folder) => resultOf(folder) !== folder.path))
const mostInAYear = computed(() => Math.max(...overview.value.years.map((year) => year.files)))

const samples = ref<string[]>([])
void Promise.all(unclear.value.slice(0, 4).map((folder) => backend.photosIn(folder.path))).then((folders) => {
  samples.value = folders.flatMap((photos) => photos.slice(0, 1))
})
</script>

<template>
  <main class="split">
    <section class="page">
      <div>
        <h1>{{ plural(overview.folders.length, 'folder') }}</h1>
        <p v-if="fine">{{ count(fine) }} already {{ fine === 1 ? 'has a clear name and stays as it is' : 'have clear names and stay as they are' }}.
          <template v-if="piles.length || unclear.length">Choose what happens to the others.</template></p>
      </div>
      <ul class="piles">
        <li v-for="pile in piles" :key="pile.id">
          <div class="between">
            <div>
              <h2>{{ plural(pile.folders.length, 'folder') }} {{ pile.folders.length === 1 ? pile.one : pile.title }}</h2>
              <p class="muted">
                {{ folderName(pile.folders[0]!.path) }} → <strong>{{ folderName(pile.folders[0]!.suggestion.label) }}</strong>
              </p>
            </div>
            <fieldset class="plain inline">
              <legend class="hidden">{{ pile.title }}</legend>
              <label class="radio"><input v-model="session.groups[pile.id]" type="radio" value="use">{{ pile.use }}</label>
              <label class="radio"><input v-model="session.groups[pile.id]" type="radio" value="keep">Leave as is</label>
            </fieldset>
          </div>
          <button type="button" class="link" :aria-expanded="open === pile.id" @click="toggle(pile.id)">
            {{ open === pile.id ? 'Hide' : 'Show' }} {{ plural(pile.folders.length, 'folder') }}
          </button>
          <FolderList v-if="open === pile.id" :folders="pile.folders" />
        </li>
        <li v-if="unclear.length" class="between">
          <div>
            <h2>{{ plural(unclear.length, 'folder') }} {{ unclear.length === 1 ? 'is' : 'are' }} unclear</h2>
            <p class="muted">Mixed photos, or no dates. They keep their names unless you review them.</p>
            <div class="thumbs"><PhotoPreview v-for="path in samples" :key="path" :path="path" /></div>
          </div>
          <button type="button" class="quiet" @click="screen = 'review'">Review {{ plural(unclear.length, 'folder') }}</button>
        </li>
      </ul>
      <div>
        <button type="button" class="link" :aria-expanded="open === 'all'" @click="toggle('all')">
          {{ open === 'all' ? 'Hide all folders' : `Browse all ${plural(overview.folders.length, 'folder')}` }}
        </button>
        <FolderList v-if="open === 'all'" :folders="overview.folders" />
      </div>
    </section>
    <aside class="tinted">
      <div>
        <h2>{{ changed.length ? `${plural(changed.length, 'folder')} will change` : 'No folder will change' }}</h2>
        <ul class="names">
          <li v-for="folder in changed.slice(0, 6)" :key="folder.path">{{ folderName(resultOf(folder)) }}</li>
          <li v-if="changed.length > 6" class="muted">and {{ count(changed.length - 6) }} more</li>
        </ul>
      </div>
      <div>
        <h2>Photos and videos per year</h2>
        <ul class="years">
          <li v-for="year in overview.years" :key="year.year ?? 0">
            <span>{{ year.year ?? 'No date' }}</span>
            <span class="bar"><span :class="{ unknown: year.year === null }" :style="{ width: `${(100 * year.files) / mostInAYear}%` }" /></span>
            <span>{{ count(year.files) }}</span>
          </li>
        </ul>
      </div>
      <details v-if="session.scan!.left_alone.length">
        <summary>{{ plural(session.scan!.left_alone.length, 'other item') }}, such as documents, will stay in place</summary>
        <ul class="names small">
          <li v-for="item in session.scan!.left_alone.slice(0, 100)" :key="item.path">{{ item.path }}<br><span class="muted">{{ item.reason }}</span></li>
          <li v-if="session.scan!.left_alone.length > 100" class="muted">and {{ count(session.scan!.left_alone.length - 100) }} more</li>
        </ul>
      </details>
      <button type="button" class="primary last" @click="screen = 'organise'">Continue</button>
    </aside>
  </main>
</template>
