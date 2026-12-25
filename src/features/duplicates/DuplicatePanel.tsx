import { useQuery } from "@tanstack/react-query"
import { useState } from "react"
import { Button } from "@/components/ui/button"
import { useSnackbar } from "@/components/ui/use-snackbar"
import { useMoveToTrash } from "@/features/library/use-move-to-trash"
import { useSelection } from "@/stores/selection"
import { duplicateReview, keepBoth, trashDuplicate } from "./api"
import { reviewText } from "./review-text"

/**
 * Above the properties of an image waiting for review: which picture it
 * repeats, what differs, and the two decisions. Nothing for any other image.
 * Its own query, so the properties never wait for it.
 */
export function DuplicatePanel({ id }: { id: string }) {
  const { data: review } = useQuery({
    queryKey: ["duplicate-review", id],
    queryFn: () => duplicateReview(id),
  })
  const selectImage = useSelection((s) => s.selectImage)
  const moveToTrash = useMoveToTrash()
  const { show } = useSnackbar()
  // The image being decided, so a second click can't decide it twice.
  const [deciding, setDeciding] = useState<string | null>(null)
  if (!review) return null

  const { note, lines } = reviewText(review)
  const decide = async (decision: () => Promise<unknown>) => {
    setDeciding(id)
    try {
      await decision()
    } catch (e) {
      show({ message: `Could not keep both: ${String(e)}` })
    } finally {
      setDeciding(null)
    }
  }

  return (
    <section
      aria-label="To review"
      className="border-border flex flex-col gap-2 border-b p-3 text-xs [overflow-wrap:anywhere]"
    >
      <p className="text-foreground">
        Same pixels as{" "}
        <button
          type="button"
          onClick={() => selectImage(review.other_id)}
          className="focus-visible:ring-ring text-left underline underline-offset-2 focus-visible:ring-1 focus-visible:outline-none"
        >
          {review.other_title}
        </button>
      </p>
      {note && <p className="text-muted-foreground">{note}</p>}
      {lines.length > 0 && (
        <ul className="text-muted-foreground flex flex-col gap-0.5 select-text">
          {lines.map((line) => (
            <li key={line}>{line}</li>
          ))}
        </ul>
      )}
      <div className="flex flex-wrap gap-2">
        <Button
          type="button"
          variant="outline"
          size="sm"
          disabled={deciding === id}
          onClick={() => void decide(() => keepBoth(id))}
        >
          Keep Both
        </Button>
        <Button
          type="button"
          variant="outline"
          size="sm"
          disabled={deciding === id}
          onClick={() =>
            void decide(() => moveToTrash([id], () => trashDuplicate(id)))
          }
        >
          Move to Trash
        </Button>
      </div>
    </section>
  )
}
