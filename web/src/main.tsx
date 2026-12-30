import { StrictMode } from 'react'
import { createRoot, hydrateRoot } from 'react-dom/client'
import App from './App'
import './styles.css'

// Clears the key that an earlier version could save for X Spaces.
try {
  sessionStorage.removeItem('aurascribe.getxapi')
  localStorage.removeItem('aurascribe.getxapi')
} catch { /* Storage is blocked, so nothing was saved. */ }

const root = document.getElementById('root')!
const app = <StrictMode>
  <App />
</StrictMode>

// The build writes the landing page into the HTML. The development server does not.
if (root.firstElementChild) hydrateRoot(root, app)
else createRoot(root).render(app)
