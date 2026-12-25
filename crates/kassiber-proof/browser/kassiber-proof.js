// Runs the checker of Kassiber Proof in a browser or in Node. The program
// expects a small operating system. This file is all of it: one input, two
// outputs, and a folder that exists only in memory. No network, no storage.

const NO_FILE = 44, NO_LINK = 28, BAD_HANDLE = 8, EXIT = Symbol();

/**
 * Runs one command, like `verify`, on `input`.
 * @param {WebAssembly.Module} module
 * @param {string[]} command
 * @param {(Uint8Array | Blob)[]} input read in order. A Blob needs a worker.
 * @returns {string} what the program printed. Throws an Error with its reason.
 */
export function run(module, command, input) {
  let memory, code = 0, place = 0, part = 0;
  const files = new Map(), open = new Map(), printed = ["", ""];
  const text = [new TextDecoder(), new TextDecoder()], words = new TextEncoder();
  const view = () => new DataView(memory.buffer);
  const bytes = (at, length) => new Uint8Array(memory.buffer, at, length);
  const name = (at, length) => new TextDecoder().decode(bytes(at, length));
  const list = command => command.map(word => words.encode(word + "\0"));
  const args = list(["kassiber-proof", ...command]);

  // Fills `into` from the input and returns how much came.
  function read(into) {
    while (part < input.length) {
      const from = input[part];
      const piece = from instanceof Uint8Array ? from.subarray(place, place + into.length)
        : new Uint8Array(new FileReaderSync().readAsArrayBuffer(from.slice(place, place + into.length)));
      into.set(piece);
      place += piece.length;
      if (piece.length || !into.length) return piece.length;
      part += 1;
      place = 0;
    }
    return 0;
  }
  const buffers = (at, count) => Array.from({ length: count }, (_, i) =>
    bytes(view().getUint32(at + 8 * i, true), view().getUint32(at + 8 * i + 4, true)));
  const sizes = values => (count, total) => {
    view().setUint32(count, values.length, true);
    view().setUint32(total, values.reduce((sum, value) => sum + value.length, 0), true);
    return 0;
  };
  const copies = values => (pointers, at) => {
    for (const [i, value] of values.entries()) {
      view().setUint32(pointers + 4 * i, at, true);
      bytes(at, value.length).set(value);
      at += value.length;
    }
    return 0;
  };

  const system = {
    args_sizes_get: sizes(args),
    args_get: copies(args),
    environ_sizes_get: sizes([]),
    environ_get: copies([]),
    random_get(at, length) {
      for (let i = 0; i < length; i += 65536) crypto.getRandomValues(bytes(at + i, Math.min(65536, length - i)));
      return 0;
    },
    clock_time_get(_clock, _precision, at) {
      view().setBigUint64(at, BigInt(Date.now()) * 1000000n, true);
      return 0;
    },
    sched_yield: () => 0,
    proc_exit(value) {
      code = value;
      throw EXIT;
    },
    // Handle 3 is the only folder, /tmp.
    fd_prestat_get(handle, at) {
      if (handle !== 3) return BAD_HANDLE;
      view().setUint32(at, 0, true);
      view().setUint32(at + 4, 4, true);
      return 0;
    },
    fd_prestat_dir_name(_handle, at) {
      bytes(at, 4).set(words.encode("/tmp"));
      return 0;
    },
    fd_fdstat_get(handle, at) {
      bytes(at, 24).fill(0);
      view().setUint8(at, handle < 3 ? 2 : handle === 3 ? 3 : 4);
      view().setBigUint64(at + 8, ~0n & 0xffffffffffffffffn, true);
      view().setBigUint64(at + 16, ~0n & 0xffffffffffffffffn, true);
      return 0;
    },
    path_open(_folder, _follow, at, length, how, _rights, _inherited, _flags, handle) {
      const path = name(at, length);
      if (how & 1) files.set(path, new Uint8Array());
      if (!files.has(path)) return NO_FILE;
      const next = 4 + open.size;
      open.set(next, { path, place: 0 });
      view().setUint32(handle, next, true);
      return 0;
    },
    fd_filestat_get(handle, at) {
      const file = open.get(handle);
      if (!file) return BAD_HANDLE;
      bytes(at, 64).fill(0);
      view().setUint8(at + 16, 4);
      view().setBigUint64(at + 32, BigInt(files.get(file.path).length), true);
      return 0;
    },
    fd_read(handle, at, count, done) {
      let total = 0;
      for (const into of buffers(at, count)) {
        let length;
        if (handle === 0) length = read(into);
        else {
          const file = open.get(handle);
          if (!file) return BAD_HANDLE;
          const piece = files.get(file.path).subarray(file.place, file.place + into.length);
          into.set(piece);
          length = piece.length;
          file.place += length;
        }
        total += length;
        if (length < into.length) break;
      }
      view().setUint32(done, total, true);
      return 0;
    },
    fd_write(handle, at, count, done) {
      let total = 0;
      for (const from of buffers(at, count)) {
        if (handle === 1 || handle === 2) printed[handle - 1] += text[handle - 1].decode(from, { stream: true });
        else {
          const file = open.get(handle);
          if (!file) return BAD_HANDLE;
          const before = files.get(file.path), after = new Uint8Array(before.length + from.length);
          after.set(before);
          after.set(from, before.length);
          files.set(file.path, after);
        }
        total += from.length;
      }
      view().setUint32(done, total, true);
      return 0;
    },
    fd_close: () => 0,
    fd_readdir(_handle, _at, _length, _cookie, done) {
      view().setUint32(done, 0, true);
      return 0;
    },
    path_readlink: () => NO_LINK,
    path_create_directory: () => 0,
    path_remove_directory: () => 0,
    path_unlink_file: () => 0,
  };
  const imports = {};
  for (const { name } of WebAssembly.Module.imports(module)) imports[name] = system[name] ?? (() => NO_FILE);
  const program = new WebAssembly.Instance(module, { wasi_snapshot_preview1: imports });
  memory = program.exports.memory;
  try { program.exports._start(); } catch (stop) {
    if (stop !== EXIT) throw new Error("the proof system stopped");
  }
  if (code) throw new Error(printed[1].trim().replace(/^kassiber-proof: /, ""));
  return printed[0];
}
