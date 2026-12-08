/** `/Users/me/code` as `~/code`, the way a person reads a path. */
export const tidyPath = (p: string): string => p.replace(/^(\/Users|\/home)\/[^/]+/, '~').replace(/^[A-Za-z]:\\Users\\[^\\]+/, '~');
