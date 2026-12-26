<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import * as backend from '../backend'
import type { Failure } from '../bindings/Failure'
import type { JobSummary } from '../bindings/JobSummary'
import ProgressPanel from '../components/ProgressPanel.vue'
import { count, folderName, plural, size } from '../format'
import { error, jobId, progress, runJob, startOver, work } from '../session'

const id = jobId.value!
const job = ref<JobSummary | null>(null)
const failures = ref<Failure[]>([])
const asking = ref(false)
const looked = ref(false)
const notStarted = computed(() => (job.value ? job.value.unfinished - failures.value.length : 0))

async function load() {
  // Keeps an error from the work that just ended on screen.
  try {
    const [jobs, failed] = await Promise.all([backend.jobs(), backend.failures(id)])
    job.value = jobs.find((candidate) => candidate.id === id) ?? null
    failures.value = failed
  } catch (problem) {
    error.value = String(problem)
  }
}
onMounted(load)

async function decide(action: typeof backend.deleteOriginals) {
  asking.value = false
  await work((onProgress) => action(id, onProgress))
  await load()
}
</script>

<template>
  <main v-if="progress" class="page"><ProgressPanel /></main>
  <main v-else-if="job" class="split">
    <section class="page">
      <div>
        <h1>{{ plural(job.copied, 'file') }} copied and checked</h1>
        <p>Every one was read back and matches its original. The new library is in {{ job.destination }}.</p>
      </div>
      <div class="buttons">
        <button v-if="notStarted > 0" type="button" class="primary" @click="runJob(id)">Continue</button>
        <button type="button" :class="notStarted > 0 ? 'quiet' : 'primary'" @click="backend.openLibrary(id)">Open the new library</button>
      </div>
      <section v-if="failures.length" class="ruled stack">
        <div>
          <h2>{{ plural(failures.length, 'file') }} need{{ failures.length === 1 ? 's' : '' }} a look</h2>
          <p>Kestrel left {{ failures.length === 1 ? 'this original' : 'these originals' }} alone.</p>
        </div>
        <ul class="rows">
          <li v-for="failure in failures.slice(0, 100)" :key="failure.path">
            <span class="grow"><strong>{{ folderName(failure.path) }}</strong><br>{{ failure.error }}</span>
          </li>
          <li v-if="failures.length > 100" class="muted">and {{ count(failures.length - 100) }} more</li>
        </ul>
        <div v-if="job.unfinished"><button type="button" class="quiet" @click="runJob(id)">Try again</button></div>
      </section>
    </section>
    <aside class="tinted">
      <template v-if="job.set_aside">
        <h2>Originals set aside</h2>
        <p>
          {{ plural(job.set_aside, 'original') }} ({{ size(job.set_aside_bytes) }}) {{ job.set_aside === 1 ? 'is' : 'are' }} set
          aside in {{ job.source }}. They stay there until you decide.
        </p>
        <div v-if="!asking" class="stack">
          <button type="button" class="primary" @click="startOver">Keep them for now</button>
          <button type="button" class="quiet" @click="decide(backend.restoreOriginals)">Put them back</button>
          <button type="button" class="danger-link" @click="asking = true; looked = false">Delete the originals…</button>
        </div>
        <div v-else class="confirm stack">
          <h3>Delete {{ plural(job.set_aside, 'original') }} for good?</h3>
          <p>
            This can’t be undone. Kestrel checks once more that every photo is safe in the new library, and keeps any
            original that isn’t.
          </p>
          <label class="radio"><input v-model="looked" type="checkbox">I’ve looked through the new library</label>
          <div class="buttons">
            <button type="button" class="quiet" @click="asking = false">Keep them</button>
            <button type="button" class="danger" :disabled="!looked" @click="decide(backend.deleteOriginals)">Check and delete</button>
          </div>
        </div>
      </template>
      <template v-else>
        <h2>Your old folders</h2>
        <p v-if="job.deleted">{{ plural(job.deleted, 'original') }} deleted, after one more check.</p>
        <p v-else-if="job.restored">{{ plural(job.restored, 'original') }} put back in {{ job.source }}.</p>
        <p v-else>Everything in {{ job.source }} is exactly as it was.</p>
        <button type="button" class="quiet" @click="startOver">Organise another folder</button>
      </template>
    </aside>
  </main>
</template>
