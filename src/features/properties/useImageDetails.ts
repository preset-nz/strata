import { keepPreviousData, useQuery } from "@tanstack/react-query"
import {
  getImageDetails,
  type ImageDetails,
} from "@/features/contact-sheet/api"

/** `keepPrevious` shows the last image's details until the new ones arrive. */
export function useImageDetails(
  id: string | null,
  keepPrevious = false
): ImageDetails | null {
  const { data } = useQuery({
    queryKey: ["image-details", id],
    queryFn: () => (id === null ? Promise.resolve(null) : getImageDetails(id)),
    enabled: id !== null,
    staleTime: 30_000,
    placeholderData: keepPrevious && id !== null ? keepPreviousData : undefined,
  })
  return data ?? null
}
