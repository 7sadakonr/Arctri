/** The split tree of one tab. */
export type Node = { pane: number } | { direction: 'row' | 'column'; children: [Node, Node] };

export const panes = (node: Node): number[] => ('pane' in node ? [node.pane] : node.children.flatMap(panes));

export function split(node: Node, target: number, added: number, direction: 'row' | 'column'): Node {
  if ('pane' in node) return node.pane === target ? { direction, children: [node, { pane: added }] } : node;
  const [a, b] = node.children;
  return { direction: node.direction, children: [split(a, target, added, direction), split(b, target, added, direction)] };
}

/** The tree without `target`; undefined when nothing is left. */
export function remove(node: Node, target: number): Node | undefined {
  if ('pane' in node) return node.pane === target ? undefined : node;
  const a = remove(node.children[0], target);
  const b = remove(node.children[1], target);
  return a && b ? { direction: node.direction, children: [a, b] } : (a ?? b);
}
