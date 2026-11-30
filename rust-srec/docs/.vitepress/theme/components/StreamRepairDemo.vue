<script setup lang="ts">
import { computed, ref } from 'vue'
import { useDocsLocale } from '../locales'

const { t } = useDocsLocale()

const repairEnabled = ref(true)

const rawSegments = computed(() => [
  {
    id: 's1',
    ts: '00:00 → 12:04',
    status: 'ok' as const,
    label: t.value.streamRepair.rawSegments.s1.label,
  },
  {
    id: 's2',
    ts: '47:51:09 (!)',
    status: 'error' as const,
    label: t.value.streamRepair.rawSegments.s2.label,
  },
  {
    id: 's3',
    ts: t.value.streamRepair.rawSegments.s3.ts,
    status: 'warn' as const,
    label: t.value.streamRepair.rawSegments.s3.label,
  },
  {
    id: 's4',
    ts: t.value.streamRepair.rawSegments.s4.ts,
    status: 'error' as const,
    label: t.value.streamRepair.rawSegments.s4.label,
  },
])

const repairedSegments = computed(() => [
  {
    id: 'r1',
    ts: '00:00 → 30:00',
    status: 'ok' as const,
    label: t.value.streamRepair.repairedSegments.r1.label,
  },
  {
    id: 'r2',
    ts: '30:00 → 45:00',
    status: 'ok' as const,
    label: t.value.streamRepair.repairedSegments.r2.label,
  },
  {
    id: 'r3',
    ts: '45:00 → 60:00',
    status: 'ok' as const,
    label: t.value.streamRepair.repairedSegments.r3.label,
  },
])
</script>

<template>
  <div class="repair-demo">
    <div class="repair-header">
      <div class="repair-heading">
        <span class="repair-eyebrow">
          {{ t.streamRepair.eyebrow }}
        </span>
        <span class="repair-subtitle">
          {{ t.streamRepair.subtitle }}
        </span>
      </div>

      <div class="repair-switch" role="tablist" :aria-label="t.streamRepair.modeAriaLabel">
        <button
          type="button"
          role="tab"
          class="switch-btn"
          :class="{ 'is-active is-raw': !repairEnabled }"
          :aria-selected="!repairEnabled"
          @click="repairEnabled = false"
        >
          {{ t.streamRepair.modeRaw }}
        </button>
        <button
          type="button"
          role="tab"
          class="switch-btn"
          :class="{ 'is-active is-repaired': repairEnabled }"
          :aria-selected="repairEnabled"
          @click="repairEnabled = true"
        >
          {{ t.streamRepair.modeRepaired }}
        </button>
      </div>
    </div>

    <div class="repair-stage" :class="repairEnabled ? 'mode-repaired' : 'mode-raw'">
      <div class="timeline-bar">
        <div class="timeline-head">
          <span class="timeline-label">
            {{ repairEnabled ? t.streamRepair.timelineRepaired : t.streamRepair.timelineRaw }}
          </span>
          <span class="timeline-pill" :class="repairEnabled ? 'pill-ok' : 'pill-err'">
            {{ repairEnabled ? t.streamRepair.pillRepaired : t.streamRepair.pillRaw }}
          </span>
        </div>

        <div class="seekbar-track" aria-hidden="true">
          <div class="seekbar-fill" />
          <div v-if="!repairEnabled" class="seekbar-glitch g1" />
          <div v-if="!repairEnabled" class="seekbar-glitch g2" />
          <div class="seekbar-head" />
        </div>
      </div>

      <div class="segments-grid">
        <div
          v-for="seg in repairEnabled ? repairedSegments : rawSegments"
          :key="seg.id"
          class="seg-card"
          :class="`seg-${seg.status}`"
        >
          <span class="seg-ts">{{ seg.ts }}</span>
          <span class="seg-label">{{ seg.label }}</span>
        </div>
      </div>

      <div class="repair-metrics">
        <div class="metric-box">
          <span class="metric-key">{{ t.streamRepair.metrics.timestamps.key }}</span>
          <span class="metric-val">
            {{
              repairEnabled
                ? t.streamRepair.metrics.timestamps.repaired
                : t.streamRepair.metrics.timestamps.raw
            }}
          </span>
        </div>
        <div class="metric-box">
          <span class="metric-key">{{ t.streamRepair.metrics.codecStalls.key }}</span>
          <span class="metric-val">
            {{
              repairEnabled
                ? t.streamRepair.metrics.codecStalls.repaired
                : t.streamRepair.metrics.codecStalls.raw
            }}
          </span>
        </div>
        <div class="metric-box">
          <span class="metric-key">{{ t.streamRepair.metrics.playback.key }}</span>
          <span class="metric-val">
            {{
              repairEnabled
                ? t.streamRepair.metrics.playback.repaired
                : t.streamRepair.metrics.playback.raw
            }}
          </span>
        </div>
      </div>
    </div>
  </div>
</template>

<style scoped>
.repair-demo {
  border: 1px solid var(--vp-c-divider);
  border-radius: 16px;
  background: var(--vp-c-bg-soft);
  padding: 22px;
  margin: 20px 0;
}

.repair-header {
  display: flex;
  flex-wrap: wrap;
  align-items: flex-start;
  justify-content: space-between;
  gap: 12px;
  margin-bottom: 16px;
}

.repair-heading {
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.repair-eyebrow {
  font-size: 11px;
  font-weight: 700;
  letter-spacing: 0.08em;
  color: var(--vp-c-brand-1);
}

.repair-subtitle {
  font-size: 13px;
  color: var(--vp-c-text-2);
}

.repair-switch {
  display: inline-flex;
  flex-wrap: wrap;
  gap: 6px;
  padding: 4px;
  border-radius: 999px;
  border: 1px solid var(--vp-c-divider);
  background: var(--vp-c-bg);
}

.switch-btn {
  padding: 6px 12px;
  border-radius: 999px;
  border: none;
  background: transparent;
  color: var(--vp-c-text-2);
  font-size: 12px;
  font-weight: 600;
  cursor: pointer;
  transition: background-color 0.2s ease, color 0.2s ease;
}

.switch-btn.is-active.is-repaired {
  background: var(--vp-c-success-soft);
  color: var(--vp-c-success-1);
}

.switch-btn.is-active.is-raw {
  background: var(--vp-c-danger-soft);
  color: var(--vp-c-danger-1);
}

.repair-stage {
  display: flex;
  flex-direction: column;
  gap: 14px;
  padding: 18px;
  border-radius: 12px;
  border: 1px solid var(--vp-c-divider);
  background: var(--vp-c-bg);
}

.timeline-head {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  margin-bottom: 10px;
}

.timeline-label {
  font-size: 13px;
  font-weight: 600;
  color: var(--vp-c-text-1);
}

.timeline-pill {
  padding: 2px 10px;
  border-radius: 999px;
  font-size: 11px;
  font-weight: 600;
}

.pill-ok {
  background: var(--vp-c-success-soft);
  color: var(--vp-c-success-1);
}

.pill-err {
  background: var(--vp-c-danger-soft);
  color: var(--vp-c-danger-1);
}

.seekbar-track {
  position: relative;
  height: 10px;
  border-radius: 999px;
  background: var(--vp-c-bg-soft);
  border: 1px solid var(--vp-c-divider);
  overflow: hidden;
}

.seekbar-fill {
  position: absolute;
  inset: 0 auto 0 0;
  border-radius: 999px;
}

.mode-repaired .seekbar-fill {
  width: 100%;
  background: linear-gradient(90deg, var(--vp-c-green-2), var(--vp-c-brand-1));
  animation: seek-smooth 4.5s linear infinite;
}

.mode-raw .seekbar-fill {
  width: 65%;
  background: var(--vp-c-red-2);
  opacity: 0.55;
  animation: seek-jitter 2.6s steps(4, end) infinite;
}

.seekbar-glitch {
  position: absolute;
  top: 0;
  bottom: 0;
  width: 10%;
  background: var(--vp-c-bg);
  opacity: 0.9;
}

.seekbar-glitch.g1 {
  left: 34%;
}

.seekbar-glitch.g2 {
  left: 58%;
}

.seekbar-head {
  position: absolute;
  top: 1px;
  bottom: 1px;
  width: 8px;
  border-radius: 999px;
  background: #ffffff;
  box-shadow: 0 0 6px rgba(0, 0, 0, 0.35);
}

.mode-repaired .seekbar-head {
  animation: head-smooth 4.5s linear infinite;
}

.mode-raw .seekbar-head {
  animation: head-jitter 2.6s steps(5, end) infinite;
}

@keyframes seek-smooth {
  0% {
    width: 6%;
  }
  100% {
    width: 100%;
  }
}

@keyframes head-smooth {
  0% {
    left: 4%;
  }
  100% {
    left: calc(100% - 10px);
  }
}

@keyframes seek-jitter {
  0% {
    width: 28%;
  }
  40% {
    width: 72%;
  }
  65% {
    width: 40%;
  }
  100% {
    width: 18%;
  }
}

@keyframes head-jitter {
  0% {
    left: 24%;
  }
  40% {
    left: 68%;
  }
  65% {
    left: 36%;
  }
  100% {
    left: 12%;
  }
}

.segments-grid {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(140px, 1fr));
  gap: 10px;
}

.seg-card {
  display: flex;
  flex-direction: column;
  gap: 3px;
  padding: 10px 12px;
  border-radius: 10px;
  border: 1px solid var(--vp-c-divider);
  background: var(--vp-c-bg-soft);
}

.seg-ok {
  border-color: var(--vp-c-success-soft);
}

.seg-warn {
  border-color: var(--vp-c-warning-2);
  background: var(--vp-c-warning-soft);
}

.seg-error {
  border-color: var(--vp-c-danger-2);
  background: var(--vp-c-danger-soft);
}

.seg-ts {
  font-family: var(--vp-font-family-mono);
  font-size: 12px;
  font-weight: 700;
  color: var(--vp-c-text-1);
}

.seg-label {
  font-size: 12px;
  color: var(--vp-c-text-2);
}

.repair-metrics {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: 10px;
}

.metric-box {
  display: flex;
  flex-direction: column;
  gap: 4px;
  padding: 10px 12px;
  border-radius: 10px;
  border: 1px solid var(--vp-c-divider);
  background: var(--vp-c-bg-soft);
}

.metric-key {
  font-size: 11px;
  font-weight: 700;
  text-transform: uppercase;
  letter-spacing: 0.04em;
  color: var(--vp-c-text-3);
}

.metric-val {
  font-size: 13px;
  line-height: 1.45;
  color: var(--vp-c-text-1);
}

@media (max-width: 720px) {
  .repair-metrics {
    grid-template-columns: 1fr;
  }
}

@media (prefers-reduced-motion: reduce) {
  .seekbar-fill,
  .seekbar-head {
    animation: none !important;
  }

  .mode-repaired .seekbar-fill {
    width: 100%;
  }

  .mode-repaired .seekbar-head {
    left: calc(100% - 10px);
  }

  .mode-raw .seekbar-fill {
    width: 48%;
  }

  .mode-raw .seekbar-head {
    left: 44%;
  }
}
</style>
