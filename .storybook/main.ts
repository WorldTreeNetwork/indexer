import { defineMain } from '@storybook/sveltekit/node';

export default defineMain({
  "stories": [
    "../src/**/*.stories.@(js|ts|svelte)"
  ],
  "addons": [],
  "framework": "@storybook/sveltekit"
});