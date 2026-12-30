import { mount } from 'svelte';
import App from './App.svelte';
import './style.css';
import './studio.css';

const target = document.getElementById('app');
if (!target) throw new Error('Missing desktop root');
mount(App, { target });
