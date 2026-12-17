<script setup lang="ts">
const curves=Array.from({length:44},(_,i)=>{
  const t=i/43
  return 'M-8 '+(131+t*65)+' C 100 '+(196-t*40)+' 117 '+(9+t*251)+' 205 '+(111+75*t)
    +' S 312 '+(297-t*323)+' 377 '+(127-t*35)+' S 466 '+(18+t*218)+' 550 '+(74+t*93)
})
</script>
<template>
<svg viewBox="0 0 510 268" preserveAspectRatio="none" aria-hidden="true" class="wave">
  <defs>
    <linearGradient id="thread"><stop stop-color="#b7a6ff" stop-opacity="0"/><stop offset=".36" stop-color="#a584f5"/><stop offset=".62" stop-color="#7254e6"/><stop offset=".82" stop-color="#706aff"/><stop offset="1" stop-color="#51c8db"/></linearGradient>
  </defs>
  <path v-for="(curve,i) in curves" :key="i" :d="curve" fill="none" stroke="url(#thread)" :stroke-opacity=".31+.42*Math.abs(i/43-.5)*2" stroke-width="1.3"/>
</svg>
</template>
