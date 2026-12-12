<script lang="ts">
  let {
    busy,
    error,
    onOpen,
  }: {
    busy: boolean;
    error: string | null;
    onOpen: () => void;
  } = $props();
</script>

<main class="connect" id="main-content" data-region="main" tabindex="-1">
  <h1>900DB</h1>
  <p class="muted">Open a SQLite file (Mod+O). New sessions start read-only.</p>

  <button type="button" onclick={onOpen} disabled={busy}>
    {busy ? "Opening…" : "Open SQLite Database"}
  </button>

  {#if error}
    <p class="error" role="alert">{error}</p>
  {/if}
</main>

<style>
  .connect {
    font-family: system-ui, sans-serif;
    max-width: 32rem;
    margin: min(6rem, 8vh) auto;
    padding: 0 1.5rem;
    color: #e2e8f0;
    text-align: center;
  }
  h1 {
    font-size: 2.25rem;
    margin: 0 0 0.5rem;
  }
  .muted {
    color: #94a3b8;
    margin-bottom: 2rem;
  }
  button {
    font: inherit;
    font-size: 1rem;
    padding: 0.7rem 1.25rem;
    border: 1px solid #334155;
    border-radius: 0.5rem;
    background: #1e293b;
    color: #e2e8f0;
    cursor: pointer;
  }
  button:hover:not(:disabled) {
    background: #273449;
  }
  button:disabled {
    opacity: 0.6;
    cursor: default;
  }
  .error {
    color: #fca5a5;
    margin-top: 1.25rem;
    font-size: 0.95rem;
    word-break: break-word;
  }
</style>
