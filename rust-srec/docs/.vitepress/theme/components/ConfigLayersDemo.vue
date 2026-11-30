<script setup lang="ts">
import { computed, reactive, ref } from 'vue'
import { useDocsLocale, type ConfigLayerKey, type ConfigScenarioId } from '../locales'

const { t } = useDocsLocale()

interface ScenarioMeta {
  id: ConfigScenarioId
  defaultEnabled: Record<'platform' | 'template' | 'streamer', boolean>
}

const scenarios: ScenarioMeta[] = [
  {
    id: 'format',
    defaultEnabled: { platform: true, template: true, streamer: false },
  },
  {
    id: 'danmu',
    defaultEnabled: { platform: true, template: false, streamer: false },
  },
  {
    id: 'workflow',
    defaultEnabled: { platform: true, template: true, streamer: true },
  },
]

const selectedScenarioId = ref<ConfigScenarioId>(scenarios[0].id)

const overrides = reactive<Record<'platform' | 'template' | 'streamer', boolean>>({
  ...scenarios[0].defaultEnabled,
})

const currentScenarioMessages = computed(
  () => t.value.configLayers.scenarios[selectedScenarioId.value],
)

function pickScenario(scenario: ScenarioMeta) {
  selectedScenarioId.value = scenario.id
  overrides.platform = scenario.defaultEnabled.platform
  overrides.template = scenario.defaultEnabled.template
  overrides.streamer = scenario.defaultEnabled.streamer
}

function toggleLayer(layer: 'platform' | 'template' | 'streamer') {
  overrides[layer] = !overrides[layer]
}

interface LayerDef {
  key: ConfigLayerKey
  priority: number
  toggleable: boolean
}

const layerDefs: LayerDef[] = [
  { key: 'global', priority: 1, toggleable: false },
  { key: 'platform', priority: 2, toggleable: true },
  { key: 'template', priority: 3, toggleable: true },
  { key: 'streamer', priority: 4, toggleable: true },
]

function isLayerEnabled(key: ConfigLayerKey): boolean {
  if (key === 'global') return true
  return overrides[key]
}

const winningLayer = computed<ConfigLayerKey>(() => {
  if (overrides.streamer) return 'streamer'
  if (overrides.template) return 'template'
  if (overrides.platform) return 'platform'
  return 'global'
})

const effectiveValue = computed(
  () => currentScenarioMessages.value.values[winningLayer.value],
)
</script>

<template>
  <div class="layers-demo">
    <div class="layers-top">
      <div class="layers-title-group">
        <span class="layers-eyebrow">
          {{ t.configLayers.eyebrow }}
        </span>
        <span class="layers-subtitle">
          {{ t.configLayers.subtitle }}
        </span>
      </div>
      <div class="scenario-pills" role="tablist" :aria-label="t.configLayers.scenariosAriaLabel">
        <button
          v-for="scenario in scenarios"
          :key="scenario.id"
          type="button"
          role="tab"
          class="scenario-pill"
          :class="{ 'is-active': scenario.id === selectedScenarioId }"
          :aria-selected="scenario.id === selectedScenarioId"
          @click="pickScenario(scenario)"
        >
          {{ t.configLayers.scenarios[scenario.id].label }}
        </button>
      </div>
    </div>

    <div class="layers-body">
      <div class="layers-stack">
        <template v-for="(layer, idx) in layerDefs" :key="layer.key">
          <button
            type="button"
            class="layer-row"
            :class="{
              'is-enabled': isLayerEnabled(layer.key),
              'is-winner': winningLayer === layer.key,
              'is-base': !layer.toggleable,
            }"
            :disabled="!layer.toggleable"
            :aria-pressed="layer.toggleable ? isLayerEnabled(layer.key) : undefined"
            @click="layer.toggleable && toggleLayer(layer.key as 'platform' | 'template' | 'streamer')"
          >
            <div class="layer-left">
              <span class="layer-index">{{ layer.priority }}</span>
              <div class="layer-meta">
                <span class="layer-name">
                  {{ t.configLayers.layers[layer.key] }}
                </span>
                <span class="layer-value">
                  {{
                    isLayerEnabled(layer.key)
                      ? currentScenarioMessages.values[layer.key]
                      : t.configLayers.notSet
                  }}
                </span>
              </div>
            </div>

            <div class="layer-right">
              <span v-if="!layer.toggleable" class="layer-badge badge-base">
                {{ t.configLayers.badges.base }}
              </span>
              <span
                v-else-if="isLayerEnabled(layer.key)"
                class="layer-badge"
                :class="winningLayer === layer.key ? 'badge-winner' : 'badge-override'"
              >
                {{
                  winningLayer === layer.key
                    ? t.configLayers.badges.activeOverride
                    : t.configLayers.badges.overridden
                }}
              </span>
              <span v-else class="layer-badge badge-inherited">
                {{ t.configLayers.badges.inherited }}
              </span>
            </div>
          </button>

          <div
            v-if="idx < layerDefs.length - 1"
            class="layer-beam"
            :class="{ 'is-active-beam': idx < layerDefs.findIndex((l) => l.key === winningLayer) }"
            aria-hidden="true"
          >
            <span class="beam-track">
              <span class="beam-pulse" />
            </span>
          </div>
        </template>
      </div>

      <div class="effective-card">
        <div class="effective-header">
          <span class="effective-label">
            {{ t.configLayers.effectiveLabel }}
          </span>
          <span class="effective-source">
            {{ t.configLayers.sourcePrefix }}
            <strong>{{ t.configLayers.layers[winningLayer] }}</strong>
          </span>
        </div>
        <div class="effective-value">{{ effectiveValue }}</div>
        <p class="effective-note">
          {{ t.configLayers.effectiveNote }}
        </p>
      </div>
    </div>
  </div>
</template>

<style scoped>
.layers-demo {
  border: 1px solid var(--vp-c-divider);
  border-radius: 16px;
  background: var(--vp-c-bg-soft);
  padding: 22px;
  margin: 20px 0;
}

.layers-top {
  display: flex;
  flex-wrap: wrap;
  align-items: flex-start;
  justify-content: space-between;
  gap: 14px;
  margin-bottom: 18px;
}

.layers-title-group {
  display: flex;
  flex-direction: column;
  gap: 3px;
}

.layers-eyebrow {
  font-size: 11px;
  font-weight: 700;
  letter-spacing: 0.08em;
  text-transform: uppercase;
  color: var(--vp-c-brand-1);
}

.layers-subtitle {
  font-size: 13px;
  color: var(--vp-c-text-2);
}

.scenario-pills {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}

.scenario-pill {
  padding: 6px 12px;
  border-radius: 999px;
  border: 1px solid var(--vp-c-divider);
  background: var(--vp-c-bg);
  color: var(--vp-c-text-2);
  font-size: 12px;
  font-weight: 500;
  cursor: pointer;
  transition: border-color 0.2s ease, background-color 0.2s ease, color 0.2s ease;
}

.scenario-pill:hover {
  border-color: var(--vp-c-brand-1);
  color: var(--vp-c-text-1);
}

.scenario-pill.is-active {
  border-color: var(--vp-c-brand-1);
  background: var(--vp-c-brand-soft);
  color: var(--vp-c-brand-1);
  font-weight: 600;
}

.layers-body {
  display: grid;
  grid-template-columns: minmax(0, 1.4fr) minmax(0, 1fr);
  gap: 18px;
  align-items: stretch;
}

.layers-stack {
  display: flex;
  flex-direction: column;
}

.layer-row {
  width: 100%;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 12px 14px;
  border-radius: 12px;
  border: 1px solid var(--vp-c-divider);
  background: var(--vp-c-bg);
  text-align: left;
  cursor: pointer;
  transition:
    border-color 0.2s ease,
    box-shadow 0.2s ease,
    opacity 0.2s ease,
    background-color 0.2s ease;
}

.layer-row.is-base {
  cursor: default;
}

.layer-row:not(.is-base):hover {
  border-color: var(--vp-c-brand-1);
}

.layer-row:not(.is-enabled) {
  opacity: 0.72;
  border-style: dashed;
}

.layer-row.is-winner {
  border-color: var(--vp-c-brand-1);
  background: var(--vp-c-bg-elv);
  box-shadow: 0 0 0 3px var(--vp-c-brand-soft);
}

.layer-left {
  display: flex;
  align-items: center;
  gap: 12px;
  min-width: 0;
}

.layer-index {
  width: 24px;
  height: 24px;
  border-radius: 50%;
  flex-shrink: 0;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  font-family: var(--vp-font-family-mono);
  font-size: 12px;
  font-weight: 700;
  background: var(--vp-c-bg-soft);
  color: var(--vp-c-text-2);
}

.layer-row.is-winner .layer-index {
  background: var(--vp-c-brand-soft);
  color: var(--vp-c-brand-1);
}

.layer-meta {
  display: flex;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
}

.layer-name {
  font-size: 14px;
  font-weight: 600;
  color: var(--vp-c-text-1);
}

.layer-value {
  font-size: 12px;
  color: var(--vp-c-text-2);
  font-family: var(--vp-font-family-mono);
}

.layer-right {
  flex-shrink: 0;
}

.layer-badge {
  display: inline-flex;
  align-items: center;
  padding: 3px 9px;
  border-radius: 999px;
  font-size: 11px;
  font-weight: 600;
  white-space: nowrap;
}

.badge-base {
  background: var(--vp-c-default-soft);
  color: var(--vp-c-text-2);
}

.badge-inherited {
  background: var(--vp-c-bg-soft);
  border: 1px solid var(--vp-c-divider);
  color: var(--vp-c-text-3);
}

.badge-override {
  background: var(--vp-c-default-soft);
  color: var(--vp-c-text-1);
}

.badge-winner {
  background: var(--vp-c-brand-soft);
  color: var(--vp-c-brand-1);
}

.layer-beam {
  height: 18px;
  display: flex;
  justify-content: flex-start;
  padding-left: 25px;
}

.beam-track {
  position: relative;
  width: 2px;
  height: 100%;
  background: var(--vp-c-divider);
  overflow: hidden;
}

.beam-pulse {
  display: block;
  width: 100%;
  height: 10px;
  background: var(--vp-c-brand-1);
  opacity: 0;
}

.layer-beam.is-active-beam .beam-track {
  background: var(--vp-c-brand-soft);
}

.layer-beam.is-active-beam .beam-pulse {
  opacity: 1;
  animation: beam-flow 1.2s ease-in-out infinite;
}

@keyframes beam-flow {
  0% {
    transform: translateY(-10px);
  }
  100% {
    transform: translateY(18px);
  }
}

.effective-card {
  display: flex;
  flex-direction: column;
  justify-content: center;
  gap: 12px;
  padding: 20px;
  border-radius: 14px;
  border: 1px solid var(--vp-c-brand-1);
  background: var(--vp-c-bg);
}

.effective-header {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}

.effective-label {
  font-size: 11px;
  font-weight: 700;
  letter-spacing: 0.08em;
  color: var(--vp-c-brand-1);
}

.effective-source {
  font-size: 12px;
  color: var(--vp-c-text-2);
}

.effective-value {
  padding: 12px 14px;
  border-radius: 10px;
  background: var(--vp-c-brand-soft);
  color: var(--vp-c-text-1);
  font-family: var(--vp-font-family-mono);
  font-size: 14px;
  font-weight: 600;
}

.effective-note {
  margin: 0 !important;
  font-size: 13px;
  line-height: 1.6;
  color: var(--vp-c-text-2);
}

@media (max-width: 768px) {
  .layers-body {
    grid-template-columns: 1fr;
  }
}

@media (prefers-reduced-motion: reduce) {
  .beam-pulse {
    animation: none;
  }
}
</style>
