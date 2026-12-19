<script lang="ts">
  // An error message that can be selected and copied as a report with
  // diagnostics (to send it on from the phone).
  import { errorReport, copyText } from './diagnostics'

  interface Props {
    text: string
    /** Where it happened, e.g. "Kamera", "Messung". */
    context?: string
    /** Show as code (monospace) instead of a red line. */
    code?: boolean
  }
  let { text, context = '', code = false }: Props = $props()
  let copied = $state<'' | 'ok' | 'fail'>('')

  async function copy() {
    copied = (await copyText(await errorReport(text, context))) ? 'ok' : 'fail'
    setTimeout(() => (copied = ''), 2500)
  }
</script>

<div class="copyerror" class:code>
  <span class="msg">{text}</span>
  <button class="ghost" onclick={copy} title="Fehlermeldung mit Diagnosedaten in die Zwischenablage kopieren">
    {copied === 'ok' ? '✓ Kopiert' : copied === 'fail' ? 'Kopieren fehlgeschlagen' : 'Kopieren'}
  </button>
</div>

<style>
  .copyerror {
    display: flex;
    gap: 8px;
    align-items: flex-start;
    color: #f07c7c;
    font-size: 13px;
    margin: 6px 0;
    pointer-events: auto;
  }
  .copyerror.code {
    color: #f0b37e;
    font-family: ui-monospace, monospace;
    justify-content: center;
  }
  .msg {
    flex: 1;
    user-select: text;
    -webkit-user-select: text;
    overflow-wrap: anywhere;
    white-space: pre-wrap;
    text-align: left;
  }
  button {
    flex: none;
    font-size: 12px;
    padding: 2px 8px;
  }
</style>
