import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import '../design/fonts.css';
import './tabs.css';
import { TabBar } from './TabBar';

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <TabBar />
  </StrictMode>
);
