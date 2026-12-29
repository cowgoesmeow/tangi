import { useState, useEffect, useRef } from "react";
import Editor from "./Editor";
import LiveLesson from "./LiveLesson";
import { demos } from "./demos";
const lessons = [
  [
    "checkout",
    "Return a value",
    "A block ends with the value it produces. Here the last expression is a choice: reject an empty order or calculate its total.",
    "Change the shipping threshold to 1500. Find the two different ways the compiler writes an if expression.",
    "/language/tour/",
  ],
  [
    "ice",
    "Pipe a collection",
    "Read the line from left to right. Array.count receives the list as its first argument. The arrow creates a predicate for each item.",
    "Count freezing readings instead. Replace x > 0 with x <= 0, then compare the loop with TypeScript’s filter.",
    "/language/tour/#pipeline-order",
  ],
  [
    "delivery",
    "Model a state",
    "Only a sent delivery has a tracking ID. Each match arm introduces the variables available in that state.",
    "Add Returned to the type and read the diagnostic. Add a matching arm that returns a message.",
    "/language/data/",
  ],
  [
    "station",
    "Separate null and absence",
    "A station name can be missing, explicitly null, or a string. Only undefined represents None.",
    "Remove the Some(null) arm. Why can the remaining Some arm no longer promise a string? Restore the arm before continuing.",
    "/language/errors/",
  ],
  [
    "readings",
    "Handle failure",
    "A valid zero and an empty collection need different answers. Result carries a number on success or a message on failure.",
    "Change the error to Err(0). Read the type mismatch, then keep the error a string and handle negative counts too.",
    "/language/errors/#recover-from-an-error",
  ],
];
export default function Studio({ compare = false }: { compare?: boolean }) {
  const chapters = compare ? demos.map((d) => [d.file, d.label, d.note, "", d.link]) : lessons;
  const [index, setIndex] = useState(0);
  const drafts = useRef(new Map<string, string>());
  useEffect(() => {
    const move = () => {
      const i = chapters.findIndex(([file]) => file === location.hash.slice(1));
      setIndex(Math.max(0, i));
      if (i >= 0)
        document
          .querySelectorAll(".studio>nav a")
          [i]?.scrollIntoView({ block: "nearest", inline: "nearest" });
    };
    move();
    window.addEventListener("hashchange", move);
    return () => window.removeEventListener("hashchange", move);
  }, [compare]);
  const [file, name, description, task, url] = chapters[index];
  const demo = demos.find((d) => d.file === file)!;
  return (
    <section className="studio">
      <nav aria-label={compare ? "Comparisons" : "Lessons"}>
        {chapters.map(([key, label], i) => (
          <a key={key} href={"#" + key} aria-current={index === i ? "step" : undefined}>
            <span>{String(i + 1).padStart(2, "0")}</span>
            {label}
          </a>
        ))}
      </nav>
      <div className="lesson">
        <div className="brief">
          <p className="eyebrow">
            {compare ? "Migration" : "Lesson"} {index + 1} / {chapters.length}
          </p>
          <h2>{name}</h2>
          <p>{description}</p>
          {compare ? (
            <>
              <h3>Handwritten TypeScript</h3>
              <Editor code={demo.typescript} label="Handwritten TypeScript" />
            </>
          ) : (
            <p>
              <strong>Try it.</strong> {task}
            </p>
          )}
          <p className="expected">
            Original example
            <br />
            <code>
              {demo.call} → {JSON.stringify(demo.result)}
            </code>
          </p>
          <a href={url}>Read the guide →</a>
        </div>
        <LiveLesson
          key={file}
          title={file + ".tg"}
          initial={demo.source}
          drafts={drafts.current}
          file={file}
          alternative={compare ? undefined : demo.typescript}
          showOutput={true}
        />
      </div>
      <div className="pager">
        {index > 0 && <a href={"#" + chapters[index - 1][0]}>← Previous</a>}
        {index + 1 < chapters.length ? (
          <a href={"#" + chapters[index + 1][0]}>Next: {chapters[index + 1][1]} →</a>
        ) : (
          <a href={compare ? "/tutorials/migration/" : "/tutorials/"}>
            {compare ? "Migrate a module" : "Build a project"} →
          </a>
        )}
      </div>
    </section>
  );
}
