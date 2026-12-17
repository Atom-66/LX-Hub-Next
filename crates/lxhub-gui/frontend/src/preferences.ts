const desktopNotificationsKey = "lxhub.desktopNotifications";

export function readDesktopNotifications(storage: Pick<Storage, "getItem">): boolean {
  return storage.getItem(desktopNotificationsKey) === "true";
}

export function saveDesktopNotifications(
  storage: Pick<Storage, "setItem">,
  enabled: boolean,
) {
  storage.setItem(desktopNotificationsKey, enabled ? "true" : "false");
}
