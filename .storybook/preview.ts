import '../src/routes/layout.css';
import { definePreview } from '@storybook/sveltekit';

export default definePreview({
	addons: [],
	parameters: {
		controls: {
			matchers: {
				color: /(background|color)$/i,
				date: /Date$/i
			}
		}
	}
});
