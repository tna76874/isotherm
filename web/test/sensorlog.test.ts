import { test } from 'node:test'
import assert from 'node:assert/strict'
import { SensorLog, deviceTurn, frameColumns, gpsTrack, thin, trackMetres } from '../src/lib/sensorlog.ts'

test('sensor log: pieces cut anywhere, out of order, curves and moment', () => {
  let csv = 'time_ms,sensor,v0,v1,v2,v3,v4,accuracy\n'
  for (let i = 0; i < 1000; i++) csv += `${1000 + i * 20},gyroscope,${i},${-i},0.5,,,3\n`
  csv += '900,pressure,1013.2,,,,,3\n5000,pressure,1012.8,,,,,\n3000,pressure,1013,,,,,3\n6000,pres'
  const log = new SensorLog()
  for (let i = 0; i < csv.length; i += 37) log.push(csv.slice(i, i + 37))
  log.end()
  const s = Object.fromEntries(log.summary().map((x) => [x.sensor, x]))
  assert.equal(s.gyroscope.count, 1000)
  assert.equal(s.gyroscope.channels, 3)
  assert.ok(Math.abs(s.gyroscope.hz - 50) < 1e-6)
  assert.equal(s.pressure.count, 3)
  const at = log.at(3010)
  assert.deepEqual(at.gyroscope.v, [100, -100, 0.5])
  assert.ok(Math.abs(at.pressure.v[0]! - 1013) < 1e-3)
  assert.equal(at.pressure.age, 10)
  const c = log.curves(1000, 20980, 100).find((x) => x.sensor === 'gyroscope')!
  assert.ok(c.times.length >= 99 && c.times.length <= 101)
  assert.equal(c.lo[0][0], 0)
  assert.equal(Math.max(...(c.hi[0] as number[])), 999)
  // Only the range asked for.
  const z = log.curves(2000, 2100, 50).find((x) => x.sensor === 'gyroscope')!
  assert.deepEqual(z.mean[0], [50, 51, 52, 53, 54, 55])
})

test('frames.csv: quoted text does not shift columns, empty cells are null', () => {
  const c = frameColumns('seq,light_lx,speech,steps\n1,12.5,"links, ""kalt""",3\n2,,,4\n')
  assert.deepEqual(c.light_lx, [12.5, null])
  assert.deepEqual(c.steps, [3, 4])
})

test('compass does not draw across the chart at north', () => {
  assert.deepEqual(thin([350, 358, 2, 10], 10, true), [350, 358, null, 10])
})

test('gps: every fix once, distance in metres', () => {
  const l = (t: number, lat: number) => JSON.stringify({ server_ms: t, gps: { lat, lon: 9, accuracy: 4, altitude: null, time_ms: Math.floor(t / 2000) } })
  const g = gpsTrack([l(1000, 48), l(1500, 48), l(3000, 48.0001), '{"server_ms":1', JSON.stringify({ gps: null })].join('\n'))
  assert.equal(g.length, 2)
  assert.ok(Math.abs(trackMetres(g).length - 11.12) < 0.05)
})

test('device turn: steady for an upright phone, where roll jumps', () => {
  for (const roll of [0, 180, -180]) assert.equal(Math.abs(deviceTurn(-90, roll)!), 0)
  // Lying on its side: pitch 0, roll ±90.
  assert.equal(deviceTurn(0, -90), 90)
  assert.equal(deviceTurn(0, 90), -90)
  assert.equal(deviceTurn(0, 0), null) // flat on the table
})
