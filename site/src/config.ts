// One place for everything that changes between deployments.
// `scripts/postbuild.mjs` repeats the repository URL for `_redirects`.

// The shell installer from the latest GitHub release (cargo-dist), through a short link on this site: no Rust needed.
const install = 'curl -LsSf https://stoic-lang.org/install.sh | sh';
// The same for Windows, in PowerShell. Both short links redirect to the latest release's installer.
const installWindows = 'powershell -c "irm https://stoic-lang.org/install.ps1 | iex"';

export const site = {
  name: 'Stoic',
  url: (import.meta.env.SITE_URL as string | undefined) ?? 'https://stoic-lang.org',
  repo: 'https://github.com/stoic-lang/stoic',
  contact: 'emir@stoic-lang.org',
  install,
  installWindows,
  // Every way to install, in the order the install box tabs them (labels: i18n `install.tabs`).
  // `os` is the systems a tab opens for (the detection is in layouts/Base.astro); the first is the default.
  installs: [
    { id: 'unix', os: ['macos', 'linux'], command: install },
    { id: 'windows', os: ['windows'], command: installWindows },
    { id: 'brew', os: [], command: 'brew install stoic-lang/tap/stoic' },
    { id: 'cargo', os: [], command: 'cargo install stoic-lang' },
  ],
  // Until the first release is published, the one way that works today.
  installFromSource: 'cargo install --git https://github.com/stoic-lang/stoic stoic-lang',
  license: 'Free and open source',
  // Analytics is off unless one of these is set at build time (see README).
  analytics: {
    cloudflareToken: import.meta.env.PUBLIC_CF_BEACON_TOKEN as string | undefined,
    plausibleDomain: import.meta.env.PUBLIC_PLAUSIBLE_DOMAIN as string | undefined,
  },
} as const;
