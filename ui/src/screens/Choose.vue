<script setup lang="ts">
import { open } from '@tauri-apps/plugin-dialog'
import { computed, onMounted, ref } from 'vue'
import * as backend from '../backend'
import type { JobSummary } from '../bindings/JobSummary'
import type { Source } from '../bindings/Source'
import ProgressPanel from '../components/ProgressPanel.vue'
import { day, plural, size } from '../format'
import { jobId, progress, screen, session, startOver, work } from '../session'

const sources = ref<Source[]>([])
const jobs = ref<JobSummary[]>([])
const chosen = ref('')
const waiting = computed(() => jobs.value.filter((job) => job.unfinished > 0 || job.set_aside > 0))

onMounted(async () => {
  await work(async () => {
    ;[sources.value, jobs.value] = await Promise.all([backend.sources(), backend.jobs()])
  })
  chosen.value = session.scan?.root ?? sources.value[0]?.path ?? ''
  if (session.scan) addFolder(session.scan.root)
})

function addFolder(path: string) {
  if (!sources.value.some((source) => source.path === path)) sources.value.push({ name: path.split(/[\\/]/).findLast(Boolean) ?? path, path, space: null })
  chosen.value = path
}

async function browse() {
  const path = await open({ directory: true, title: 'Choose a folder with photos' })
  if (path) addFolder(path)
}

async function scan() {
  const path = chosen.value
  const result = await work((onProgress) => backend.scan(path, onProgress))
  if (!result) return
  startOver()
  session.scan = result
  screen.value = 'duplicates'
}

function openJob(job: JobSummary) {
  jobId.value = job.id
  screen.value = 'finish'
}

const waitingFor = (job: JobSummary) =>
  job.unfinished
    ? `${plural(job.unfinished, 'file')} still to do`
    : `${plural(job.set_aside, 'original')} set aside, waiting for your decision`

const facts = [
  ['Scanning only reads', 'Nothing is moved or changed until you start in the Organise step.'],
  ['Every copy is checked', 'It is read back and compared with the original.'],
  ['Existing files are never overwritten', 'If a name is taken, the new file gets a number.'],
  ['Originals are deleted only if you confirm', 'You are asked at the end, after a move.'],
  ['Everything stays on this computer', 'No photos are uploaded.'],
]
</script>

<template>
  <main class="split">
    <section class="page">
      <div>
        <h1>Choose what to organise</h1>
        <p>Select a drive or a folder with photos and videos.</p>
      </div>
      <ProgressPanel v-if="progress" />
      <template v-else>
        <fieldset class="boxed">
          <legend class="hidden">Drives and folders</legend>
          <label v-for="source in sources" :key="source.path" class="option">
            <input v-model="chosen" type="radio" name="source" :value="source.path">
            <span>
              <strong>{{ source.name }}</strong><br>
              <span class="muted">
                {{ source.space ? `${size(source.space.total - source.space.free)} used of ${size(source.space.total)}` : source.path }}
              </span>
            </span>
          </label>
          <button type="button" class="link padded" @click="browse">Choose another folder…</button>
        </fieldset>
        <div><button type="button" class="primary" :disabled="!chosen" @click="scan">Scan</button></div>
        <section v-if="waiting.length" class="ruled">
          <h2>Unfinished</h2>
          <ul class="rows">
            <li v-for="job in waiting" :key="job.id">
              <span class="grow">
                {{ job.source }}, {{ day(job.created_at) }}<br>
                <span class="muted">{{ waitingFor(job) }}</span>
              </span>
              <button type="button" class="link" @click="openJob(job)">Open</button>
            </li>
          </ul>
        </section>
      </template>
    </section>
    <aside class="tinted">
      <h2>What happens to your files</h2>
      <dl class="facts">
        <div v-for="[title, text] in facts" :key="title">
          <dt>{{ title }}</dt>
          <dd>{{ text }}</dd>
        </div>
      </dl>
    </aside>
  </main>
</template>
