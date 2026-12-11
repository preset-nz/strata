import { useQuery } from "@tanstack/react-query"
import { describeSummary } from "@/features/contact-sheet/api"
import { summaryText } from "@/features/describe/properties"
import { useSearchRequest } from "@/stores/search-request"

/** The Description group for several images: how many are described and the tags they share. */
export function DescribeSummary({ ids }: { ids: string[] }) {
  const request = useSearchRequest((s) => s.request)
  const { data } = useQuery({
    queryKey: ["describe-summary", ids],
    queryFn: () => describeSummary(ids),
  })
  if (!data) return null
  return (
    <div className="border-border space-y-2 border-t p-3">
      <p className="text-muted-foreground text-xs">
        {summaryText(data.described, data.total)}
      </p>
      {data.shared_tags.length > 0 && (
        <div className="flex flex-wrap gap-1">
          {data.shared_tags.map((tag) => (
            <button
              key={tag}
              type="button"
              title={`Search for ${tag}`}
              onClick={() => request(tag)}
              className="border-border bg-muted/40 text-foreground hover:bg-muted border px-1.5 py-0.5 text-[11px]"
            >
              {tag}
            </button>
          ))}
        </div>
      )}
    </div>
  )
}
