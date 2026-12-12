import { useEffect, useId, useRef, useState } from "react"

import { Button } from "@/components/ui/button"
import { Input } from "@/components/ui/input"
import { registerOverlay } from "@/lib/overlay"

type Props = {
  /** Where it will be made, for the hint. */
  root: string
  onCreate: (name: string, description: string) => void
  onCancel: () => void
}

/** File › New Project…: a name (which becomes the folder and the key) and a description. */
export function NewProjectDialog({ root, onCreate, onCancel }: Props) {
  const [name, setName] = useState("")
  const [description, setDescription] = useState("")
  const nameId = useId()
  const descriptionId = useId()
  const nameRef = useRef<HTMLInputElement>(null)
  useEffect(() => registerOverlay(), [])
  useEffect(() => nameRef.current?.focus(), [])
  const submit = () => {
    if (name.trim()) onCreate(name.trim(), description.trim())
  }
  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-label="New Project"
      className="bg-background/60 fixed inset-0 z-50 flex items-start justify-center pt-24 backdrop-blur-sm"
      onClick={(e) => {
        // Only the backdrop itself, not clicks that bubble up from the form.
        if (e.target === e.currentTarget) onCancel()
      }}
      onKeyDown={(e) => {
        if (e.key === "Escape") {
          e.stopPropagation()
          onCancel()
        }
      }}
    >
      <form
        onSubmit={(e) => {
          e.preventDefault()
          submit()
        }}
        className="border-border bg-card flex w-96 flex-col gap-3 rounded-md border p-4 shadow-xl"
      >
        <h2 className="text-sm font-semibold">New Project</h2>
        <div className="flex flex-col gap-1 text-xs">
          <label htmlFor={nameId}>Name</label>
          <Input
            id={nameId}
            ref={nameRef}
            value={name}
            onChange={(e) => setName(e.target.value)}
            placeholder="Night Drive"
          />
        </div>
        <div className="flex flex-col gap-1 text-xs">
          <label htmlFor={descriptionId}>Description</label>
          <Input
            id={descriptionId}
            value={description}
            onChange={(e) => setDescription(e.target.value)}
            placeholder="Optional"
          />
        </div>
        <p className="text-muted-foreground text-[10px]">
          Makes{" "}
          <span className="select-text">
            {root}/{name.trim() || "…"}
          </span>{" "}
          with its project.preset. The apps add their folders when they first
          save into it.
        </p>
        <div className="flex justify-end gap-2">
          <Button type="button" variant="outline" size="sm" onClick={onCancel}>
            Cancel
          </Button>
          <Button type="submit" size="sm" disabled={!name.trim()}>
            Create
          </Button>
        </div>
      </form>
    </div>
  )
}
