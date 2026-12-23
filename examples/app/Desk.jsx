import React, { useState } from "react";

export default function Desk() {
  const [open, setOpen] = useState(4);
  const [done, setDone] = useState(0);
  return (
    <main>
      <h1>Studio desk</h1>
      <p>Today’s work</p>
      <section>
        <h2>In progress</h2>
        <output>{open}</output>
        <div className="row">
          <button onClick={() => setOpen(open + 1)}>Add task</button>
          <button onClick={() => setOpen(open - 1)}>Remove</button>
        </div>
      </section>
      <section>
        <h2>Completed</h2>
        <output>{done}</output>
        <div className="row">
          <button onClick={() => setDone(done + 1)}>Finish task</button>
          <button onClick={() => setDone(0)}>Reset</button>
        </div>
      </section>
    </main>
  );
}
