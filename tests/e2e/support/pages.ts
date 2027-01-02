/** The operator panel's own pages (data-page in app/templates/admin.html) and the permission each needs. Module pages come and go. */
export const NAV: Record<string, string> = {
  health: 'session.view', audio: 'audio.manage', targets: 'targets.manage', panels: 'panels.view', alerts: 'alerts.view',
  urls: 'session.view', overlay: 'overlays.view', recordings: 'recordings.view', schedules: 'schedules.view',
  blocklist: 'blocklist.manage', credentials: 'credentials.manage', appearance: 'settings.manage', aimodels: 'settings.manage',
  users: 'users.view', audit: 'audit.view', modules: 'modules.view', racks: 'network.view', network: 'network.view', spare: 'spare.manage',
};
/** The modules roles.e2e.ts, shell.e2e.ts and styles.e2e.ts run with. */
export const USUAL = ['ndi', 'intercom', 'remote_access', 'intercom_remote', 'talkback'];
