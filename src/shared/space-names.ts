const ADJ = ['amber', 'brisk', 'calm', 'deft', 'eager', 'fleet', 'gentle', 'keen', 'lucid', 'nimble', 'plucky', 'quiet', 'rapid', 'sunny', 'tidy', 'vivid'];
const NOUN = ['otter', 'falcon', 'maple', 'comet', 'harbor', 'lynx', 'meadow', 'pebble', 'ridge', 'sparrow', 'tundra', 'willow', 'yarrow', 'ember', 'glacier', 'heron'];

/** A readable random name such as `calm-otter`; `rand` is injectable for tests. */
export function randomName(rand: () => number = Math.random): string {
  const pick = <T,>(xs: T[]): T => xs[Math.floor(rand() * xs.length) % xs.length]!;
  return `${pick(ADJ)}-${pick(NOUN)}`;
}
