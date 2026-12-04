import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import { App } from './App';
import { followThemeChanges } from './lib/theme';
import '@k8slens/lds/style.css';
import './styles/globals.css';

const rootEl = document.getElementById('root');
if (!rootEl) throw new Error('No #root element');

followThemeChanges();

createRoot(rootEl).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
