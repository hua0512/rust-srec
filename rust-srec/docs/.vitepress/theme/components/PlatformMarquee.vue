<script setup lang="ts">
import { computed, ref } from 'vue'
import { useDocsLocale, type PlatformId } from '../locales'

const { t, localePath } = useDocsLocale()

interface PlatformEntry {
  id: PlatformId
  protocol: string
  danmu: boolean
  color: string
  path: string
}

// Exact 14 built-in platforms; exactly 9 have built-in Danmu providers
// (Bilibili, Douyin, Douyu, Huya, Twitch, SOOP, Bigo Live, TikTok, Twitcasting).
const platforms: PlatformEntry[] = [
  { id: 'bilibili', protocol: 'FLV / HLS', danmu: true, color: '#fb7299', path: '/platforms/bilibili' },
  { id: 'douyin', protocol: 'FLV / HLS', danmu: true, color: '#fe2c55', path: '/platforms/douyin' },
  { id: 'douyu', protocol: 'FLV', danmu: true, color: '#ff6a00', path: '/platforms/douyu' },
  { id: 'huya', protocol: 'FLV / HLS', danmu: true, color: '#f59e0b', path: '/platforms/huya' },
  { id: 'twitch', protocol: 'HLS', danmu: true, color: '#9146ff', path: '/platforms/twitch' },
  { id: 'soop', protocol: 'HLS', danmu: true, color: '#3b82f6', path: '/platforms/soop' },
  { id: 'bigo', protocol: 'HLS', danmu: true, color: '#06b6d4', path: '/platforms/bigo' },
  { id: 'tiktok', protocol: 'FLV / HLS', danmu: true, color: '#14b8a6', path: '/platforms/tiktok' },
  { id: 'twitcasting', protocol: 'HLS', danmu: true, color: '#2563eb', path: '/platforms/others#twitcasting' },
  { id: 'pandatv', protocol: 'HLS', danmu: false, color: '#ec4899', path: '/platforms/others#pandatv' },
  { id: 'picarto', protocol: 'HLS / MP4', danmu: false, color: '#22c55e', path: '/platforms/others#picarto' },
  { id: 'redbook', protocol: 'FLV / HLS', danmu: false, color: '#ff2442', path: '/platforms/others#redbook' },
  { id: 'weibo', protocol: 'FLV / HLS', danmu: false, color: '#eab308', path: '/platforms/others#weibo' },
  { id: 'acfun', protocol: 'FLV', danmu: false, color: '#fd4c5d', path: '/platforms/others#acfun' },
]

const rowOne = platforms.slice(0, 7)
const rowTwo = platforms.slice(7)

const viewMode = ref<'marquee' | 'all' | 'danmu'>('marquee')

const visiblePlatforms = computed(() =>
  viewMode.value === 'danmu' ? platforms.filter((p) => p.danmu) : platforms,
)

const overviewLink = computed(() => localePath('/platforms/'))

function platformHref(item: PlatformEntry): string {
  return localePath(t.value.platformMarquee.platformPathOverrides?.[item.id] ?? item.path)
}
</script>

<template>
  <div class="platform-marquee">
    <div class="platform-toolbar">
      <div class="platform-filters" role="group" :aria-label="t.platformMarquee.filtersAriaLabel">
        <button
          type="button"
          class="filter-pill"
          :class="{ 'is-active': viewMode === 'marquee' }"
          :aria-pressed="viewMode === 'marquee'"
          @click="viewMode = 'marquee'"
        >
          {{ t.platformMarquee.viewShowcase }}
        </button>
        <button
          type="button"
          class="filter-pill"
          :class="{ 'is-active': viewMode === 'all' }"
          :aria-pressed="viewMode === 'all'"
          @click="viewMode = 'all'"
        >
          {{ t.platformMarquee.viewAll }}
        </button>
        <button
          type="button"
          class="filter-pill"
          :class="{ 'is-active': viewMode === 'danmu' }"
          :aria-pressed="viewMode === 'danmu'"
          @click="viewMode = 'danmu'"
        >
          {{ t.platformMarquee.viewDanmu }}
        </button>
      </div>
      <a class="platform-overview-link" :href="overviewLink">
        <span>{{ t.platformMarquee.overviewLinkText }}</span>
        <span aria-hidden="true">→</span>
      </a>
    </div>

    <!-- Dual-row infinite marquee -->
    <div v-if="viewMode === 'marquee'" class="marquee-stack">
      <div class="marquee-row">
        <div class="marquee-track marquee-track-left">
          <div class="marquee-group">
            <a
              v-for="item in rowOne"
              :key="item.id"
              :href="platformHref(item)"
              class="platform-card platform-card-marquee"
              :style="{ '--platform-accent': item.color }"
            >
              <div class="platform-card-top">
                <span class="platform-name-wrap">
                  <span class="platform-dot" aria-hidden="true" />
                  <span class="platform-name">{{ t.platformMarquee.platforms[item.id] }}</span>
                </span>
                <span v-if="item.danmu" class="danmu-badge">
                  {{ t.platformMarquee.danmuBadge }}
                </span>
              </div>
              <div class="platform-card-bottom">
                <span class="platform-proto">{{ item.protocol }}</span>
                <span class="platform-arrow" aria-hidden="true">→</span>
              </div>
            </a>
          </div>

          <div class="marquee-group marquee-group-dup" aria-hidden="true">
            <a
              v-for="item in rowOne"
              :key="`dup-1-${item.id}`"
              :href="platformHref(item)"
              tabindex="-1"
              class="platform-card platform-card-marquee"
              :style="{ '--platform-accent': item.color }"
            >
              <div class="platform-card-top">
                <span class="platform-name-wrap">
                  <span class="platform-dot" aria-hidden="true" />
                  <span class="platform-name">{{ t.platformMarquee.platforms[item.id] }}</span>
                </span>
                <span v-if="item.danmu" class="danmu-badge">
                  {{ t.platformMarquee.danmuBadge }}
                </span>
              </div>
              <div class="platform-card-bottom">
                <span class="platform-proto">{{ item.protocol }}</span>
                <span class="platform-arrow" aria-hidden="true">→</span>
              </div>
            </a>
          </div>
        </div>
      </div>

      <div class="marquee-row">
        <div class="marquee-track marquee-track-right">
          <div class="marquee-group">
            <a
              v-for="item in rowTwo"
              :key="item.id"
              :href="platformHref(item)"
              class="platform-card platform-card-marquee"
              :style="{ '--platform-accent': item.color }"
            >
              <div class="platform-card-top">
                <span class="platform-name-wrap">
                  <span class="platform-dot" aria-hidden="true" />
                  <span class="platform-name">{{ t.platformMarquee.platforms[item.id] }}</span>
                </span>
                <span v-if="item.danmu" class="danmu-badge">
                  {{ t.platformMarquee.danmuBadge }}
                </span>
              </div>
              <div class="platform-card-bottom">
                <span class="platform-proto">{{ item.protocol }}</span>
                <span class="platform-arrow" aria-hidden="true">→</span>
              </div>
            </a>
          </div>

          <div class="marquee-group marquee-group-dup" aria-hidden="true">
            <a
              v-for="item in rowTwo"
              :key="`dup-2-${item.id}`"
              :href="platformHref(item)"
              tabindex="-1"
              class="platform-card platform-card-marquee"
              :style="{ '--platform-accent': item.color }"
            >
              <div class="platform-card-top">
                <span class="platform-name-wrap">
                  <span class="platform-dot" aria-hidden="true" />
                  <span class="platform-name">{{ t.platformMarquee.platforms[item.id] }}</span>
                </span>
                <span v-if="item.danmu" class="danmu-badge">
                  {{ t.platformMarquee.danmuBadge }}
                </span>
              </div>
              <div class="platform-card-bottom">
                <span class="platform-proto">{{ item.protocol }}</span>
                <span class="platform-arrow" aria-hidden="true">→</span>
              </div>
            </a>
          </div>
        </div>
      </div>
    </div>

    <!-- Static grid mode (All 14 / With Danmu 9) -->
    <div v-else class="platform-grid">
      <a
        v-for="item in visiblePlatforms"
        :key="item.id"
        :href="platformHref(item)"
        class="platform-card"
        :style="{ '--platform-accent': item.color }"
      >
        <div class="platform-card-top">
          <span class="platform-name-wrap">
            <span class="platform-dot" aria-hidden="true" />
            <span class="platform-name">{{ t.platformMarquee.platforms[item.id] }}</span>
          </span>
          <span v-if="item.danmu" class="danmu-badge">
            {{ t.platformMarquee.danmuBadge }}
          </span>
        </div>
        <div class="platform-card-bottom">
          <span class="platform-proto">{{ item.protocol }}</span>
          <span class="platform-arrow" aria-hidden="true">→</span>
        </div>
      </a>
    </div>
  </div>
</template>

<style scoped>
.platform-marquee {
  display: flex;
  flex-direction: column;
  gap: 18px;
}

.platform-toolbar {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
}

.platform-filters {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
}

.filter-pill {
  padding: 6px 14px;
  border-radius: 999px;
  border: 1px solid var(--vp-c-divider);
  background: var(--vp-c-bg-soft);
  color: var(--vp-c-text-2);
  font-size: 13px;
  font-weight: 500;
  cursor: pointer;
  transition: border-color 0.2s ease, background-color 0.2s ease, color 0.2s ease;
}

.filter-pill:hover {
  border-color: var(--vp-c-brand-1);
  color: var(--vp-c-text-1);
}

.filter-pill.is-active {
  border-color: var(--vp-c-brand-1);
  background: var(--vp-c-brand-soft);
  color: var(--vp-c-brand-1);
  font-weight: 600;
}

.platform-overview-link {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  font-size: 13px;
  font-weight: 600;
  color: var(--vp-c-brand-1);
  text-decoration: none;
}

.platform-overview-link:hover {
  text-decoration: underline;
}

/* Dual-row infinite marquee */
.marquee-stack {
  display: flex;
  flex-direction: column;
  gap: 12px;
  -webkit-mask-image: linear-gradient(
    to right,
    transparent 0%,
    #000 7%,
    #000 93%,
    transparent 100%
  );
  mask-image: linear-gradient(
    to right,
    transparent 0%,
    #000 7%,
    #000 93%,
    transparent 100%
  );
}

.marquee-row {
  overflow: hidden;
  padding: 4px 0;
}

.marquee-track {
  display: flex;
  width: max-content;
  will-change: transform;
}

.marquee-track-left {
  animation: marquee-scroll-left 36s linear infinite;
}

.marquee-track-right {
  animation: marquee-scroll-right 40s linear infinite;
}

.marquee-row:hover .marquee-track,
.marquee-row:focus-within .marquee-track {
  animation-play-state: paused;
}

.marquee-group {
  display: flex;
  gap: 12px;
  padding-right: 12px;
  flex-shrink: 0;
}

@keyframes marquee-scroll-left {
  0% {
    transform: translateX(0);
  }
  100% {
    transform: translateX(-50%);
  }
}

@keyframes marquee-scroll-right {
  0% {
    transform: translateX(-50%);
  }
  100% {
    transform: translateX(0);
  }
}

/* Grid layout */
.platform-grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(176px, 1fr));
  gap: 12px;
}

.platform-card {
  display: flex;
  flex-direction: column;
  justify-content: space-between;
  gap: 12px;
  padding: 14px 16px;
  border-radius: 12px;
  border: 1px solid var(--vp-c-divider);
  background: var(--vp-c-bg-soft);
  text-decoration: none !important;
  transition:
    border-color 0.2s ease,
    transform 0.2s ease,
    background-color 0.2s ease,
    box-shadow 0.2s ease;
}

.platform-card-marquee {
  width: 204px;
  flex-shrink: 0;
}

.platform-card:hover {
  border-color: color-mix(in srgb, var(--platform-accent) 68%, var(--vp-c-brand-1));
  background: var(--vp-c-bg-elv);
  transform: translateY(-2px);
  box-shadow: 0 10px 24px -14px color-mix(in srgb, var(--platform-accent) 46%, transparent);
}

.platform-card-top {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}

.platform-name-wrap {
  display: inline-flex;
  align-items: center;
  gap: 8px;
  min-width: 0;
}

.platform-dot {
  width: 8px;
  height: 8px;
  border-radius: 50%;
  flex-shrink: 0;
  background: var(--platform-accent);
  box-shadow: 0 0 0 3px color-mix(in srgb, var(--platform-accent) 20%, transparent);
  transition: box-shadow 0.2s ease, transform 0.2s ease;
}

.platform-card:hover .platform-dot {
  transform: scale(1.12);
  box-shadow: 0 0 0 4px color-mix(in srgb, var(--platform-accent) 30%, transparent);
}

.platform-name {
  font-size: 15px;
  font-weight: 600;
  color: var(--vp-c-text-1);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.danmu-badge {
  display: inline-flex;
  align-items: center;
  padding: 2px 7px;
  border-radius: 999px;
  background: var(--vp-c-brand-soft);
  color: var(--vp-c-brand-1);
  font-size: 11px;
  font-weight: 600;
  line-height: 1.4;
  white-space: nowrap;
}

.platform-card-bottom {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}

.platform-proto {
  font-family: var(--vp-font-family-mono);
  font-size: 11px;
  color: var(--vp-c-text-3);
}

.platform-arrow {
  font-size: 13px;
  color: var(--vp-c-text-3);
  transition: transform 0.2s ease, color 0.2s ease;
}

.platform-card:hover .platform-arrow {
  color: var(--platform-accent);
  transform: translateX(2px);
}

@media (prefers-reduced-motion: reduce) {
  .marquee-stack {
    -webkit-mask-image: none;
    mask-image: none;
  }

  .marquee-row {
    overflow: visible;
    padding: 0;
  }

  .marquee-track {
    width: 100%;
    animation: none;
  }

  .marquee-group {
    width: 100%;
    padding-right: 0;
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(176px, 1fr));
    gap: 12px;
  }

  .marquee-group-dup {
    display: none;
  }

  .platform-card-marquee {
    width: auto;
  }

  .platform-card,
  .platform-dot,
  .platform-arrow {
    transition: none;
    transform: none;
  }
}
</style>
