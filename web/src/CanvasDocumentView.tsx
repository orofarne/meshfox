import { useEffect, useRef, useState, type MouseEvent } from "react";
import { NodeBodyContent, type MeshNodeData } from "./MeshNode";
import type { CanvasNode } from "./types";

/** One link in a section's "Leads to" / "Referenced from" list. */
interface DocLink {
  id: string;
  title: string;
  label?: string;
}

interface DocLinks {
  out: DocLink[];
  in: DocLink[];
}

/**
 * Turns the graph's edges into per-node text links, so the flat document has
 * no arrows to follow by eye. Every `meshfox:edge` (an `extraParents` entry)
 * is listed on both ends. A structural parent→child edge is already the
 * heading hierarchy, so it's listed only when it carries an `edgeLabel`
 * (otherwise a root with thirty children would announce thirty links).
 */
export function collectDocLinks(nodes: readonly CanvasNode[]): Map<string, DocLinks> {
  const titles = new Map(nodes.map((n) => [n.id, n.title]));
  const links = new Map<string, DocLinks>(nodes.map((n) => [n.id, { out: [], in: [] }]));
  const add = (from: string, to: string, label?: string) => {
    const a = links.get(from);
    const b = links.get(to);
    if (!a || !b) return;
    a.out.push({ id: to, title: titles.get(to) ?? to, label });
    b.in.push({ id: from, title: titles.get(from) ?? from, label });
  };
  for (const n of nodes) {
    if (n.parent && n.edgeLabel) add(n.parent, n.id, n.edgeLabel);
    for (const e of n.extraParents ?? []) add(e.from, n.id, e.label);
  }
  return links;
}

/** How far below the page's top edge (px) a heading counts as "reached". */
const ACTIVE_SECTION_OFFSET_PX = 80;

/** Scrolls to a section and moves keyboard/screen-reader focus to its heading. */
function jumpTo(e: MouseEvent, id: string) {
  e.preventDefault();
  const heading = document.getElementById(`doc-h-${id}`);
  if (!heading) return;
  heading.scrollIntoView({ block: "start" });
  heading.focus();
}

function LinkList({ heading, items }: Readonly<{ heading: string; items: DocLink[] }>) {
  if (items.length === 0) return null;
  return (
    <div className="mesh-doc-links">
      <strong>{heading}</strong>
      <ul>
        {items.map((l, i) => (
          <li key={`${l.id}-${i}`}>
            <a href={`#doc-${l.id}`} onClick={(e) => jumpTo(e, l.id)}>
              {l.label ? `${l.label}: ${l.title}` : l.title}
            </a>
          </li>
        ))}
      </ul>
    </div>
  );
}

/**
 * The whole canvas as one read-only page: a table of contents, then every
 * node in tree order as a section (heading, the same live body a card shows,
 * and its edges as text links). Positions and sizes play no part.
 */
export function CanvasDocumentView({
  canvasNodes,
  dataById,
  initialSectionId,
}: Readonly<{
  canvasNodes: readonly CanvasNode[];
  dataById: ReadonlyMap<string, MeshNodeData>;
  /** The `#node` the page was opened with: scrolled to once it is there. */
  initialSectionId?: string | null;
}>) {
  const links = collectDocLinks(canvasNodes);
  const sections = canvasNodes.filter((n) => dataById.has(n.id));
  const rootTitle = sections[0]?.title ?? "Document";

  // The section being read, for the contents: the last one whose heading has
  // reached the top of the page (or the last one at all once scrolled to the
  // very bottom, which its heading may never get to).
  const mainRef = useRef<HTMLElement>(null);
  const tocRef = useRef<HTMLElement>(null);
  const [activeId, setActiveId] = useState<string | null>(null);
  const sectionKey = sections.map((n) => n.id).join("\n");
  useEffect(() => {
    const root = mainRef.current;
    if (!root || sections.length < 2) return;
    let frame = 0;
    const update = () => {
      frame = 0;
      const top = root.getBoundingClientRect().top + ACTIVE_SECTION_OFFSET_PX;
      let current = sections[0].id;
      for (const n of sections) {
        const el = document.getElementById(`doc-${n.id}`);
        if (!el) continue;
        if (el.getBoundingClientRect().top > top) break;
        current = n.id;
      }
      const scrollable = root.scrollHeight > root.clientHeight + 2;
      if (scrollable && root.scrollTop + root.clientHeight >= root.scrollHeight - 2) {
        current = sections[sections.length - 1].id;
      }
      setActiveId(current);
    };
    const schedule = () => {
      if (!frame) frame = requestAnimationFrame(update);
    };
    root.addEventListener("scroll", schedule, { passive: true });
    window.addEventListener("resize", schedule);
    update();
    return () => {
      root.removeEventListener("scroll", schedule);
      window.removeEventListener("resize", schedule);
      if (frame) cancelAnimationFrame(frame);
    };
  }, [sectionKey]);

  const hasShownInitial = useRef<string | null>(null);
  useEffect(() => {
    if (!initialSectionId || hasShownInitial.current === initialSectionId) return;
    const heading = document.getElementById(`doc-h-${initialSectionId}`);
    if (!heading) return;
    hasShownInitial.current = initialSectionId;
    heading.scrollIntoView({ block: "start" });
  }, [initialSectionId, sectionKey]);

  // A long contents list scrolls on its own: keep the current entry in view.
  useEffect(() => {
    const nav = tocRef.current;
    const link = nav?.querySelector<HTMLElement>('[aria-current="location"]');
    if (!nav || !link) return;
    const n = nav.getBoundingClientRect();
    const l = link.getBoundingClientRect();
    if (l.top < n.top) nav.scrollTop -= n.top - l.top;
    else if (l.bottom > n.bottom) nav.scrollTop += l.bottom - n.bottom;
  }, [activeId]);

  return (
    <main ref={mainRef} className="mesh-document mesh-canvas-document" aria-label={rootTitle}>
      <div className={sections.length > 1 ? "mesh-doc-layout mesh-doc-layout-toc" : "mesh-doc-layout"}>
        {sections.length > 1 && (
          <nav ref={tocRef} aria-label="Contents" className="mesh-doc-toc">
            <ul>
              {sections.map((n) => (
                <li key={n.id} style={{ paddingLeft: `${Math.max(0, n.level - 1) * 1.1}rem` }}>
                  <a
                    href={`#doc-${n.id}`}
                    aria-current={n.id === activeId ? "location" : undefined}
                    onClick={(e) => jumpTo(e, n.id)}
                  >
                    {n.title}
                  </a>
                </li>
              ))}
            </ul>
          </nav>
        )}
        <div className="mesh-document-content">
        {sections.map((n) => {
          const data = dataById.get(n.id)!;
          const Heading = `h${Math.min(Math.max(n.level, 1), 6)}` as "h1";
          const l = links.get(n.id);
          return (
            <section key={n.id} id={`doc-${n.id}`} className="mesh-doc-section" data-node-id={n.id} aria-labelledby={`doc-h-${n.id}`}>
              <Heading id={`doc-h-${n.id}`} tabIndex={-1}>
                {n.title}
              </Heading>
              <NodeBodyContent data={data} nodeId={n.id} />
              <LinkList heading="Leads to" items={l?.out ?? []} />
              <LinkList heading="Referenced from" items={l?.in ?? []} />
            </section>
          );
        })}
        </div>
      </div>
    </main>
  );
}
