// Phone-sized window (upright or on its side): options as tabs instead of a side column.

const q = window.matchMedia('(max-width: 820px), (max-height: 500px)')

export const layout = $state({ phone: q.matches })
q.addEventListener('change', () => (layout.phone = q.matches))

const KEY = 'isotherm.sections'
const saved: Record<string, boolean> = JSON.parse(localStorage.getItem(KEY) ?? '{}')
/** Which sections of the side column are open, as the user left them. */
export const wasOpen = (id: string, byDefault: boolean) => saved[id] ?? byDefault
export function rememberOpen(id: string, open: boolean) {
  saved[id] = open
  localStorage.setItem(KEY, JSON.stringify(saved))
}
