// Writes the landing page into dist/index.html, so it reads before, or without, JavaScript.
import { readFileSync, writeFileSync } from 'node:fs'
import { createServer } from 'vite'

process.env.NODE_ENV = 'production'
const file = new URL('../dist/index.html', import.meta.url)
const page = readFileSync(file, 'utf8')
const empty = '<div id="root"></div>'
if (page.split(empty).length !== 2) throw new Error('dist/index.html has no empty root to fill')

// The questions come from the structured data in the page itself.
const faq = /<script type="application\/ld\+json" id="faq">([\s\S]*?)<\/script>/.exec(page)[1]
globalThis.document = { getElementById: id => id === 'faq' ? { textContent: faq } : null }

const server = await createServer({
  mode: 'production', appType: 'custom', logLevel: 'error', server: { middlewareMode: true, ws: false }, optimizeDeps: { noDiscovery: true },
})
try {
  const { render } = await server.ssrLoadModule('/src/prerender.tsx')
  // The content policy blocks inline styles. React sets them once it runs.
  const html = render().replace(/ style="[^"]*"/g, '')
  if (!html.includes('Know who said what.') || !html.includes('Common questions')) throw new Error('The landing page came out incomplete')
  writeFileSync(file, page.replace(empty, () => `<div id="root">${html}</div>`))
  console.log(`Landing page written into index.html: ${html.length} characters`)
} finally {
  await server.close()
}
