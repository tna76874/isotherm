<script lang="ts">
  import qrcode from 'qrcode-generator'

  let { text }: { text: string } = $props()

  const code = $derived.by(() => {
    const q = qrcode(0, 'M')
    q.addData(text)
    q.make()
    const n = q.getModuleCount()
    let d = ''
    for (let y = 0; y < n; y++) for (let x = 0; x < n; x++) if (q.isDark(y, x)) d += `M${x} ${y}h1v1h-1z`
    return { n, d }
  })
</script>

<!-- With the quiet zone of four modules that scanners need. -->
<svg viewBox="-4 -4 {code.n + 8} {code.n + 8}" role="img" aria-label="QR-Code: {text}" shape-rendering="crispEdges">
  <rect x="-4" y="-4" width="100%" height="100%" fill="#fff" />
  <path d={code.d} fill="#000" />
</svg>

<style>
  svg {
    display: block;
    width: min(260px, 100%);
    border-radius: 10px;
  }
</style>
