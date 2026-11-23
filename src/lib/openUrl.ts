export async function openExternalUrl(url: string): Promise<void> {
  const trimmed = url.trim();
  if (!trimmed || (!trimmed.startsWith('http://') && !trimmed.startsWith('https://'))) return;
  try {
    const isTauri = typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
    if (isTauri) {
      const { invoke } = await import('@tauri-apps/api/core');
      await invoke('open_external_url', { url: trimmed });
    } else {
      window.open(trimmed, '_blank', 'noopener,noreferrer');
    }
  } catch (err) {
    console.error('Failed to open external URL:', trimmed, err);
  }
}
