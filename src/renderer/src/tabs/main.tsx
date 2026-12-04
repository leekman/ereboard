import '../bridge/tabBar';
import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import '../design/fonts.css';
import '../design/tokens.css';
import './tabs.css';
import { TabBar } from './TabBar';
import { TAB_BAR_HEIGHT, TAB_BAR_LEFT_INSET } from '@shared/tabs';

// The bar's geometry comes from the constants main lays the views out with.
const root = document.documentElement.style;
root.setProperty('--tab-bar-height', `${TAB_BAR_HEIGHT}px`);
root.setProperty('--tab-bar-left-inset', `${TAB_BAR_LEFT_INSET}px`);

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <TabBar />
  </StrictMode>
);
