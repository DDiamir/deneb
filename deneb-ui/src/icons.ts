export type IconName =
  | "server-start"
  | "server-stop"
  | "server-restart"
  | "stop-backup"
  | "restart-backup"
  | "restore-backup"
  | "server-add"
  | "connection-refresh"
  | "settings-gear"
  | "maintenance-wrench"
  | "auto-restart-clock"
  | "tab-console"
  | "tab-players"
  | "tab-mods"
  | "tab-fabric"
  | "backup-delete"
  | "modal-close"
  | "warning";

const svgCache = new Map<IconName, Promise<string | null>>();

function fetchSvgSource(name: IconName): Promise<string | null> {
  const existing = svgCache.get(name);
  if (existing) return existing;

  const pending = fetch(`/icons/${name}.svg`)
    .then(async (res) => {
      if (!res.ok) return null;
      return await res.text();
    })
    .catch(() => null);

  svgCache.set(name, pending);
  return pending;
}

function mountSvgInto(el: HTMLElement, svgText: string): void {
  const parsed = new DOMParser().parseFromString(svgText, "image/svg+xml");
  const root = parsed.documentElement;
  if (!root || root.tagName.toLowerCase() !== "svg") return;

  const svgNode = document.importNode(root, true);
  svgNode.removeAttribute("width");
  svgNode.removeAttribute("height");
  svgNode.removeAttribute("class");
  svgNode.setAttribute("aria-hidden", "true");
  svgNode.setAttribute("focusable", "false");
  el.replaceChildren(svgNode);
}

async function hydrateElement(el: HTMLElement): Promise<void> {
  const raw = el.dataset.icon as IconName | undefined;
  if (!raw) return;
  const svgText = await fetchSvgSource(raw);
  if (svgText) {
    mountSvgInto(el, svgText);
  }
}

/**
 * Hydrates all `[data-icon]` placeholders inside `root` with inline SVG nodes
 * loaded from `/icons/<name>.svg` so icons inherit `currentColor` and `:disabled` state.
 */
export async function hydrateIcons(root: ParentNode = document): Promise<void> {
  const targets = Array.from(root.querySelectorAll<HTMLElement>("[data-icon]"));
  await Promise.all(targets.map((el) => hydrateElement(el)));
}

/**
 * Creates a dynamically hydrated `.ui-icon` element for programmatic buttons/rows.
 */
export function createIcon(
  name: IconName,
  sizeClass?: "ui-icon-sm" | "ui-icon-lg",
  extraClass?: string,
): HTMLSpanElement {
  const span = document.createElement("span");
  span.className = ["ui-icon", sizeClass, extraClass].filter(Boolean).join(" ");
  span.dataset.icon = name;
  span.setAttribute("aria-hidden", "true");
  void hydrateElement(span);
  return span;
}
