import { StrictMode } from 'react';
import { createRoot, hydrateRoot } from 'react-dom/client';
import { BrowserRouter } from 'react-router';
import './styles/global.css';
import { App } from './App';
import { preloadRoute } from './lib/preload';

const rawBase = import.meta.env.BASE_URL || '/';
const basename = rawBase === '/' ? undefined : rawBase.replace(/\/$/, '');

async function mount() {
  const rootEl = document.getElementById('root');
  if (!rootEl) return;

  await preloadRoute(window.location.pathname);

  const tree = (
    <StrictMode>
      <BrowserRouter basename={basename}>
        <App />
      </BrowserRouter>
    </StrictMode>
  );

  if (rootEl.hasChildNodes() && !rootEl.innerHTML.includes('<!--app-html-->')) {
    hydrateRoot(rootEl, tree);
  } else {
    createRoot(rootEl).render(tree);
  }
}

void mount();
