// The site is static: every page is prerendered, and the search page renders in the browser.
export const prerender = true;
// Every page is a directory with an index.html, which any static host serves
// without a rewrite rule (Mjolnir Sites does not map /search to search.html).
export const trailingSlash = 'always';
