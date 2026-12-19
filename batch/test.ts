// Runs the tool on a small made-up measurement; needs no models (nothing to hear or read).
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { parseCsv } from './files.ts'

const tool = path.join(import.meta.dirname, 'nachbereiten.ts')
const run = (...a: string[]) => execFileSync(process.execPath, [tool, ...a], { encoding: 'utf8' })

function measurement(dir: string, words: string) {
  fs.mkdirSync(dir, { recursive: true })
  const put = (f: string, s: string) => fs.writeFileSync(path.join(dir, f), s)
  put('session.json', JSON.stringify({ format: 'isotherm-session/1', id: 'm', name: 'Küche, oben', started_ms: 1000, ended_ms: 9000, frames: 2 }))
  put('frames.isr', '')
  put('frames.csv', 'seq,time_ms,min_c,mean_c,max_c,floor_est,speech,text_in_picture\n1,1000,15,20,30,0,,\n2,5000,16,21,220.5,1,,\n')
  put('markers.jsonl', `{"time_ms":4900,"kind":"location","label":"Küche"}\n{"time_ms":4000,"kind":"voice","label":"Tonspur","audio":"voice-4000.webm"}\n{"cut o`)
  put('voice-4000.webm', 'x')
  put('transcript.json', JSON.stringify({ tracks: [{ audio: 'voice-4000.webm', start_ms: 4000, segments: [{ start_ms: 4000, end_ms: 6000, text: words }] }] }))
  put('README.md', '# M\n\n## Files\n\n- `frames.csv`: x\n- `voice-<ms>.*`: y\n\n## Not processed yet\n\nrun\n\n## frames.csv\n')
}

test('transcribed sound is deleted, summary and tables are written, a second run does nothing', () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'isotherm-'))
  try {
    const a = path.join(root, 'sub', 'a'), b = path.join(root, 'b')
    measurement(a, 'Der Herd, "sehr" heiß.')
    measurement(b, 'und')
    const before = fs.readFileSync(path.join(a, 'markers.jsonl'), 'utf8')
    assert.match(run(root, '--probe'), /1 × Ton löschen/)
    assert.equal(fs.readFileSync(path.join(a, 'markers.jsonl'), 'utf8'), before)
    run(root, '--ton-behalten')
    assert.ok(fs.existsSync(path.join(a, 'voice-4000.webm')))
    run(root)
    assert.ok(!fs.existsSync(path.join(a, 'voice-4000.webm')))
    // A single word is no transcript: that sound stays.
    assert.ok(fs.existsSync(path.join(b, 'voice-4000.webm')))
    assert.match(fs.readFileSync(path.join(a, 'markers.jsonl'), 'utf8'), /"audio_deleted":true\}\n\{"cut o$/)
    const rows = parseCsv(fs.readFileSync(path.join(a, 'frames.csv'), 'utf8'))
    assert.equal(rows[1][6], '')
    assert.equal(rows[2][6], 'Der Herd, "sehr" heiß.')
    const s = fs.readFileSync(path.join(a, 'summary.md'), 'utf8')
    assert.match(s, /\*\*Ort:\*\* Küche \[Bild 2; 16,0–220,5 °C, Mittel 21,0; Stockwerk \+1\]/)
    const readme = fs.readFileSync(path.join(a, 'README.md'), 'utf8')
    assert.ok(readme.includes('`summary.md`') && !readme.includes('Not processed') && !readme.includes('voice-') && readme.includes('## frames.csv'))
    assert.match(fs.readFileSync(path.join(root, 'overview.md'), 'utf8'), /\[Küche, oben\]\(sub\/a\/summary\.md\)/)
    assert.match(run(root), /sub\/a: .*war schon fertig/)
  } finally {
    fs.rmSync(root, { recursive: true, force: true })
  }
})
