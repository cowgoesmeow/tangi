import { randomUUID } from "node:crypto";
import { DatabaseSync } from "node:sqlite";

export interface Task {
  id: string;
  title: string;
}

export interface TaskRepository {
  create(title: string): Task | undefined;
  find(id: string): Task | undefined;
}

export function openTasks(filename: string): TaskRepository & { close(): void } {
  const db = new DatabaseSync(filename);
  db.exec(`CREATE TABLE IF NOT EXISTS tasks (
    id TEXT PRIMARY KEY NOT NULL,
    title TEXT NOT NULL UNIQUE
  ) STRICT`);
  const insert = db.prepare("INSERT INTO tasks (id, title) VALUES (?, ?) ON CONFLICT(title) DO NOTHING");
  const select = db.prepare("SELECT title FROM tasks WHERE id = ?");
  return {
    create(title) {
      const id = randomUUID();
      return insert.run(id, title).changes === 1 ? { id, title } : undefined;
    },
    find(id) {
      const row = select.get(id);
      if (!row) return undefined;
      if (typeof row.title !== "string") throw new Error("Invalid stored task title");
      return { id, title: row.title };
    },
    close: () => db.close(),
  };
}
