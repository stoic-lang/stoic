// One place for everything that changes between deployments.
// `scripts/postbuild.mjs` repeats the repository URL for `_redirects`.
export const site = {
  name: 'Stoic',
  url: (import.meta.env.SITE_URL as string | undefined) ?? 'https://stoic-lang.org',
  repo: 'https://github.com/stoic-lang/stoic',
  contact: 'emir@stoic-lang.org',
  // The shell installer from the latest GitHub release (cargo-dist), through a short link on this site: no Rust needed.
  install: 'curl -LsSf https://stoic-lang.org/install.sh | sh',
  // The same for Windows, in PowerShell. Both short links redirect to the latest release's installer.
  installWindows: 'powershell -c "irm https://stoic-lang.org/install.ps1 | iex"',
  license: 'Free and open source',
  // Analytics is off unless one of these is set at build time (see README).
  analytics: {
    cloudflareToken: import.meta.env.PUBLIC_CF_BEACON_TOKEN as string | undefined,
    plausibleDomain: import.meta.env.PUBLIC_PLAUSIBLE_DOMAIN as string | undefined,
  },
} as const;
