<script setup lang="ts">
import { computed, ref } from 'vue'
import * as backend from '../backend'
import PhotoPreview from '../components/PhotoPreview.vue'
import ProgressPanel from '../components/ProgressPanel.vue'
import { count, day, folderName, plural, size } from '../format'
import { leftOut, openFolders, progress, session, work } from '../session'

const MOST_SETS = 100

const duplicates = computed(() => session.scan!.duplicates)
/** The set that shows best what a duplicate is. */
const example = computed(() =>
  duplicates.value.sets.reduce((most, set) => (set.extras.length > most.extras.length ? set : most), duplicates.value.sets[0]!),
)
const showAll = ref(false)
const setIndex = ref(0)
const similarSet = computed(() => session.similar?.[setIndex.value])

async function lookForSimilar() {
  const found = await work(backend.findSimilar)
  if (found) session.similar = found
}

function keepOnly(path: string | null) {
  if (path) session.onlyKeep[setIndex.value] = path
  else delete session.onlyKeep[setIndex.value]
}
</script>

<template>
  <main class="page wide">
    <ProgressPanel v-if="progress" />
    <template v-else>
      <div v-if="duplicates.extra_files">
        <h1>{{ plural(duplicates.extra_files, 'exact duplicate') }}</h1>
        <p>
          Each one is byte-for-byte the same as another file. Leaving them out of the new library saves
          {{ size(duplicates.extra_bytes) }}.
        </p>
      </div>
      <div v-else>
        <h1>No exact duplicates</h1>
        <p>Kestrel compared all {{ plural(session.scan!.files, 'file') }}.</p>
      </div>

      <section v-if="duplicates.extra_files" class="boxed example">
        <div class="picture"><PhotoPreview :path="example.kept" /></div>
        <div class="grow">
          <h2>Example: one photo in {{ count(example.extras.length + 1) }} places</h2>
          <ul class="rows compact">
            <li><strong class="grow">{{ folderName(example.kept) }}</strong><strong>Kept</strong></li>
            <li v-for="extra in example.extras.slice(0, 4)" :key="extra" class="muted">
              <span class="grow">{{ folderName(extra) }}</span>Extra copy
            </li>
          </ul>
          <p class="muted">The copy in the most descriptive folder is kept.</p>
        </div>
        <fieldset class="plain">
          <legend class="hidden">What to do with extra copies</legend>
          <label class="radio"><input v-model="session.keepExtraCopies" type="radio" :value="false">Keep one of each</label>
          <label class="radio"><input v-model="session.keepExtraCopies" type="radio" :value="true">Keep every copy</label>
          <button type="button" class="link" :aria-expanded="showAll" @click="showAll = !showAll">
            {{ showAll ? 'Hide the list' : `See all ${count(duplicates.extra_files)}` }}
          </button>
        </fieldset>
      </section>
      <ul v-if="showAll" class="rows compact">
        <li v-for="set in duplicates.sets.slice(0, MOST_SETS)" :key="set.kept">
          <span class="grow">
            <strong>{{ folderName(set.kept) }}</strong>
            <template v-for="extra in set.extras" :key="extra"><br><span class="muted">{{ folderName(extra) }}</span></template>
          </span>
        </li>
        <li v-if="duplicates.sets.length > MOST_SETS" class="muted">
          Showing {{ MOST_SETS }} of {{ plural(duplicates.sets.length, 'set') }}.
        </li>
      </ul>

      <section v-if="session.similar === null" class="ruled stack">
        <h2>Similar photos</h2>
        <p>
          Kestrel can also look for edits, smaller versions and shots taken in a row. It opens every photo, so it can take
          a while in a large library. You can skip this.
        </p>
        <div><button type="button" class="quiet" @click="lookForSimilar">Look for similar photos</button></div>
      </section>
      <section v-else-if="!similarSet" class="ruled"><h2>No similar photos found</h2></section>
      <section v-else class="ruled stack">
        <div class="between">
          <div>
            <h2>{{ plural(session.similar.length, 'set') }} of similar photos</h2>
            <p>All are kept unless you choose otherwise. A photo you leave out stays where it is today.</p>
          </div>
          <span class="buttons">
            <button type="button" class="quiet" :disabled="setIndex === 0" @click="setIndex--">Previous</button>
            <span class="numbers">Set {{ count(setIndex + 1) }} of {{ count(session.similar.length) }}</span>
            <button type="button" class="quiet" :disabled="setIndex + 1 === session.similar.length" @click="setIndex++">Next</button>
          </span>
        </div>
        <fieldset class="plain">
          <legend class="hidden">Which of these to keep</legend>
          <label class="radio">
            <input type="radio" :name="`set-${setIndex}`" :checked="!session.onlyKeep[setIndex]" @change="keepOnly(null)">Keep all
          </label>
          <div class="photos">
            <div v-for="photo in similarSet" :key="photo.path">
              <PhotoPreview :path="photo.path" />
              <p><strong>{{ photo.width }} × {{ photo.height }}, {{ size(photo.bytes) }}</strong><br>
                {{ folderName(photo.path) }}<br>
                <span class="muted">{{ photo.taken ? day(photo.taken) : 'No date' }}</span></p>
              <label class="radio">
                <input type="radio" :name="`set-${setIndex}`" :checked="session.onlyKeep[setIndex] === photo.path" @change="keepOnly(photo.path)">Keep only this
              </label>
            </div>
          </div>
        </fieldset>
      </section>
      <div class="actions">
        <span v-if="leftOut.length" class="muted">{{ plural(leftOut.length, 'similar photo') }} left out</span>
        <button type="button" class="primary" @click="openFolders">Continue</button>
      </div>
    </template>
  </main>
</template>
