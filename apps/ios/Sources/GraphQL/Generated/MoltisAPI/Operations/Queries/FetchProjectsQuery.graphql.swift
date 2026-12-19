// @generated
// This file was automatically generated and should not be edited.

@_exported import ApolloAPI
@_spi(Execution) @_spi(Unsafe) import ApolloAPI

extension MoltisAPI {
  nonisolated struct FetchProjectsQuery: GraphQLQuery {
    static let operationName: String = "FetchProjects"
    static let operationDocument: ApolloAPI.OperationDocument = .init(
      definition: .init(
        #"query FetchProjects { projects { __typename list { __typename id label directory systemPrompt autoWorktree detected } } }"#
      ))

    public init() {}

    nonisolated struct Data: MoltisAPI.SelectionSet {
      let __data: DataDict
      init(_dataDict: DataDict) { __data = _dataDict }

      static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.QueryRoot }
      static var __selections: [ApolloAPI.Selection] { [
        .field("projects", Projects.self),
      ] }
      static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
        FetchProjectsQuery.Data.self
      ] }

      /// Project queries.
      var projects: Projects { __data["projects"] }

      /// Projects
      ///
      /// Parent Type: `ProjectQuery`
      nonisolated struct Projects: MoltisAPI.SelectionSet {
        let __data: DataDict
        init(_dataDict: DataDict) { __data = _dataDict }

        static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.ProjectQuery }
        static var __selections: [ApolloAPI.Selection] { [
          .field("__typename", String.self),
          .field("list", [List].self),
        ] }
        static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
          FetchProjectsQuery.Data.Projects.self
        ] }

        /// List all projects.
        var list: [List] { __data["list"] }

        /// Projects.List
        ///
        /// Parent Type: `Project`
        nonisolated struct List: MoltisAPI.SelectionSet {
          let __data: DataDict
          init(_dataDict: DataDict) { __data = _dataDict }

          static var __parentType: any ApolloAPI.ParentType { MoltisAPI.Objects.Project }
          static var __selections: [ApolloAPI.Selection] { [
            .field("__typename", String.self),
            .field("id", String?.self),
            .field("label", String?.self),
            .field("directory", String?.self),
            .field("systemPrompt", String?.self),
            .field("autoWorktree", Bool?.self),
            .field("detected", Bool?.self),
          ] }
          static var __fulfilledFragments: [any ApolloAPI.SelectionSet.Type] { [
            FetchProjectsQuery.Data.Projects.List.self
          ] }

          var id: String? { __data["id"] }
          var label: String? { __data["label"] }
          var directory: String? { __data["directory"] }
          var systemPrompt: String? { __data["systemPrompt"] }
          var autoWorktree: Bool? { __data["autoWorktree"] }
          var detected: Bool? { __data["detected"] }
        }
      }
    }
  }

}