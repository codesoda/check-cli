import { execFile } from 'node:child_process';
import { lstat, open, realpath } from 'node:fs/promises';
import { isAbsolute, join, parse, relative, sep } from 'node:path';
import { promisify } from 'node:util';
import type { Snapshot } from '../shared/checks.ts';

type Code = Extract<Snapshot, { status: 'error' }>['code'];
export class Failure extends Error {
  readonly code: Code;
  constructor(code: Code) {
    super(code);
    this.code = code;
  }
}

export type ResolveWorkspace = (id: string) => Promise<{
  id: string; workspaceDirectory?: string | null;
} | null | undefined>;

export async function root(id: string, resolve: ResolveWorkspace) {
  try {
    const workspace = await resolve(id);
    const cwd = workspace?.workspaceDirectory;
    if (workspace?.id === id && cwd && isAbsolute(cwd)) return await realpath(cwd);
  } catch { /* Never forward SDK errors or paths. */ }
  throw new Failure('workspace');
}

async function readable(cwd: string, path: string, state: boolean) {
  try {
    // Only an absent directory entry counts as missing, not a dangling symlink.
    const entry = await lstat(path).catch((error: NodeJS.ErrnoException) => {
      if (error.code !== 'ENOENT') throw error;
    });
    if (!entry) return null;
    const target = await realpath(path);
    const rel = relative(cwd, target);
    if (isAbsolute(rel) || rel === '..' || rel.startsWith(`..${sep}`)) throw new Failure('unsafe');
    const stat = await lstat(target);
    if (!stat.isFile() || stat.nlink !== 1) throw new Failure('unsafe');
    if (state && stat.size > 4 * 1024 * 1024) throw new Failure('too_large');
    // Check silently skips locking on any open failure. Verify actual read access.
    const handle = await open(target, 'r');
    await handle.close();
    return target;
  } catch (error) {
    if (error instanceof Failure) throw error;
    throw new Failure('unreadable');
  }
}

export async function preflight(cwd: string) {
  const file = await readable(cwd, join(cwd, '.check.json'), true);
  if (!file) return null;
  // Check canonicalizes the state first, then calls Path::with_extension("lock").
  const { dir, name } = parse(file);
  const lock = join(dir, `${name}.lock`);
  if (file === lock || await readable(cwd, lock, false) === file) throw new Failure('unsafe');
  return file;
}

const run = promisify(execFile);
export async function invoke(cwd: string, file: string, args: string[]) {
  const executable = process.env.CHECK_PASEO_EXECUTABLE;
  if (!executable || !isAbsolute(executable)) throw new Failure('unconfigured');
  try {
    const { stdout } = await run(executable, ['--file', file, '--json', ...args], {
      cwd, shell: false, timeout: 3000, killSignal: 'SIGKILL', maxBuffer: 2 * 1024 * 1024,
      encoding: 'buffer', windowsHide: true,
    });
    return JSON.parse(new TextDecoder('utf-8', { fatal: true }).decode(stdout)) as unknown;
  } catch (error) {
    const { code, killed, stderr } = error as { code?: string; killed?: boolean; stderr?: Buffer };
    if (code === 'ENOENT') throw new Failure('missing');
    if (code === 'ERR_CHILD_PROCESS_STDIO_MAXBUFFER') throw new Failure('too_large');
    if (killed) throw new Failure('timeout');
    if (error instanceof SyntaxError || code === 'ERR_ENCODING_INVALID_ENCODED_DATA'
      || /^error: (invalid check file:|unsupported schema version:)/.test(stderr?.toString() ?? '')) {
      throw new Failure('invalid');
    }
    throw new Failure('unavailable');
  }
}
