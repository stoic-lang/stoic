// One place for everything that changes between deployments.
// `scripts/postbuild.mjs` repeats the repository URL for `_redirects`.
export const site = {
  name: 'Stoic',
  url: (import.meta.env.SITE_URL as string | undefined) ?? 'https://stoic-lang.org',
  repo: 'https://github.com/stoic-lang/stoic',
  contact: 'emir@stoic-lang.org',
  // The shell installer from the latest GitHub release (cargo-dist): no Rust needed.
  install: "curl --proto '=https' --tlsv1.2 -LsSf https://github.com/stoic-lang/stoic/releases/latest/download/stoic-lang-installer.sh | sh",
  license: 'Free and open source',
  // Analytics is off unless one of these is set at build time (see README).
  analytics: {
    cloudflareToken: import.meta.env.PUBLIC_CF_BEACON_TOKEN as string | undefined,
    plausibleDomain: import.meta.env.PUBLIC_PLAUSIBLE_DOMAIN as string | undefined,
  },
} as const;
