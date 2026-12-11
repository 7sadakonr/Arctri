/// <reference types="vite/client" />

declare module '*.mjs?worker&inline' {
  const workerConstructor: {
    new (options?: { name?: string }): Worker;
  };
  export default workerConstructor;
}

