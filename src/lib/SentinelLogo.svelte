<script lang="ts">
  let { height = 22 }: { height?: number } = $props();
</script>

<svg
  xmlns="http://www.w3.org/2000/svg"
  viewBox="0 0 432 52"
  {height}
  width={(height * 432) / 52}
  fill="currentColor"
  role="img"
  aria-label="SENTINEL"
  class="sentinel-logo"
>
  <!-- S -->
  <path
    d="M12.5 0 H52 L48 10 H14.5 C11.5 10 10.5 11.4 10.5 14.5 C10.5 17.6 11.5 19.5 14.5 19.5 H39.5 C48.5 19.5 53 24.2 53 33.5 V37.5 C53 46.8 48.2 51.5 39 51.5 H0 L4 41.5 H38 C41.2 41.5 42.5 40 42.5 36.8 V34.2 C42.5 31 41.2 29.5 38 29.5 H13.5 C4.5 29.5 0 24.8 0 15.8 V13.5 C0 4.5 4.8 0 12.5 0 Z"
  />
  <!-- E (floating top bar + lower hook) -->
  <path d="M62 0 H111 L107 10 H62 Z" />
  <path
    d="M62 20 H107 L103 30 H72.5 V37.5 C72.5 40.3 73.8 41.5 76.8 41.5 H110 L106 51.5 H73.5 C65.8 51.5 62 47.4 62 39.2 V20 Z"
  />
  <!-- N -->
  <path
    d="M119 0 H131.5 L162.5 35.8 V0 H173 V51.5 H160.5 L129.5 15.7 V51.5 H119 Z"
  />
  <!-- T -->
  <path
    d="M183 0 H234 L230 10 H212 V51.5 H201 V10 H179 Z"
  />
  <!-- I -->
  <path d="M240 0 H251.5 V51.5 H240 Z" />
  <!-- N -->
  <path
    d="M262 0 H274.5 L305.5 35.8 V0 H316 V51.5 H303.5 L272.5 15.7 V51.5 H262 Z"
  />
  <!-- E -->
  <path d="M326 0 H375 L371 10 H326 Z" />
  <path
    d="M326 20 H371 L367 30 H336.5 V37.5 C336.5 40.3 337.8 41.5 340.8 41.5 H374 L370 51.5 H337.5 C329.8 51.5 326 47.4 326 39.2 V20 Z"
  />
  <!-- L -->
  <path
    d="M383 0 H393.5 V37.5 C393.5 40.3 394.8 41.5 397.8 41.5 H431 L427 51.5 H394.5 C386.8 51.5 383 47.4 383 39.2 V0 Z"
  />
</svg>

<style>
  .sentinel-logo {
    display: block;
    flex-shrink: 0;
  }
</style>
