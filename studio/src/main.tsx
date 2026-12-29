import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import App from './App'
import NewStudioPage from './NewStudioPage'
import './styles.css'

const legacy = new URLSearchParams(window.location.search).has('legacy')

createRoot(document.getElementById('root')!).render(
  <StrictMode>{legacy ? <App /> : <NewStudioPage />}</StrictMode>,
)
