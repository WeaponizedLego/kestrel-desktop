<script setup lang="ts">
import { computed } from 'vue'
import StepHeader from './components/StepHeader.vue'
import Choose from './screens/Choose.vue'
import Duplicates from './screens/Duplicates.vue'
import Finish from './screens/Finish.vue'
import Folders from './screens/Folders.vue'
import Organise from './screens/Organise.vue'
import Review from './screens/Review.vue'
import Working from './screens/Working.vue'
import { error, screen } from './session'

const screens = {
  choose: Choose,
  duplicates: Duplicates,
  folders: Folders,
  review: Review,
  organise: Organise,
  working: Working,
  finish: Finish,
}
const current = computed(() => screens[screen.value])
</script>

<template>
  <StepHeader />
  <p v-if="error" class="error" role="alert">
    {{ error }}
    <button type="button" class="link" @click="error = ''">Dismiss</button>
  </p>
  <component :is="current" />
</template>
