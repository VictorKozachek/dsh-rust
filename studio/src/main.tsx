import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import App from './App'
import NewStudioPage from './NewStudioPage'
import './styles.css'

const legacy = window.location.pathname.startsWith('/legacy')

createRoot(document.getElementById('root')!).render(
  <StrictMode>{legacy ? <App /> : <NewStudioPage />}</StrictMode>,
)
