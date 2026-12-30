import axe from 'axe-core';
import { expect } from 'vitest';

export async function checkStructure() {
  // Structural rules run in jsdom. Layout and contrast need an actual WebView.
  const results = await axe.run(document.body, {
    runOnly: {
      type: 'rule',
      values: [
        'button-name',
        'label',
        'select-name',
        'heading-order',
        'aria-valid-attr',
        'aria-valid-attr-value',
        'aria-allowed-attr',
        'aria-required-attr',
        'aria-hidden-focus',
        'nested-interactive',
      ],
    },
  });
  expect(results.violations.map((v) => [v.id, v.nodes.map((n) => n.target)])).toEqual([]);
}
